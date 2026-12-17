use std::path::Path;

use anyhow::Context;
use mads_core::{
    events::EventSink,
    gaps::{
        GapPath, Gaps, IntentBook, check, find_gaps,
        intent::{JudgeConfig, Judged, estimate_tokens, judge},
        new_folder, texts_to_judge, write,
    },
    input::{Input, load_input},
    optimize::read_reports,
    perf::{AccountDetail, account_detail},
};
use mads_providers::{build_drivers, preflight};

use crate::{
    cli::{AgentArgs, CliError, GapsArgs, usage},
    render::{Format, pump},
};

/// Where the judged intents are kept, in `--out`.
pub const INTENT_BOOK: &str = "gaps-intent.json";

/// Wrong input (business file, reports folder, a missing report or catalog, the provider) exits
/// 2 before anything is written or any model runs.
pub async fn run(args: GapsArgs, format: Format) -> anyhow::Result<i32> {
    let input = load_input(&args.business)
        .map_err(|e| usage(format!("{}: {e}", args.business.display())))?;
    let files = read_reports(&args.reports).map_err(|e| usage(e.to_string()))?;
    let detail = account_detail(&files);
    check(&input, &detail).map_err(|e| usage(e.to_string()))?;
    let book_path = args.out.join(INTENT_BOOK);
    let mut book = IntentBook::load(&book_path).map_err(|e| CliError {
        code: 1,
        message: format!("cannot read {}: {e}", book_path.display()),
    })?;
    let texts = if args.skip_intent {
        Vec::new()
    } else {
        texts_to_judge(&input, &detail, &book, args.max_judged)
    };
    let dir = if texts.is_empty() {
        new_folder(&args.out)?
    } else {
        judge_intents(&args, &input, &texts, &mut book, &book_path, format).await?
    };
    let gaps = find_gaps(&input, &detail, &book).map_err(|e| usage(e.to_string()))?;
    write(&dir, &gaps).with_context(|| format!("cannot write {}", dir.display()))?;
    eprintln!("{}", summary(&gaps, &detail));
    println!("{}", dir.display());
    Ok(0)
}

/// Builds the provider, says what it will cost, runs the missions and keeps every label they
/// gave, even when a batch fails. Returns the new gaps folder, which holds the transcripts.
async fn judge_intents(
    args: &GapsArgs,
    input: &Input,
    texts: &[String],
    book: &mut IntentBook,
    book_path: &Path,
    format: Format,
) -> anyhow::Result<std::path::PathBuf> {
    let selection = args.agent.selection();
    let drivers = build_drivers(&selection).map_err(|e| usage(e.to_string()))?;
    preflight(&selection)
        .await
        .map_err(|e| usage(e.to_string()))?;
    eprintln!(
        "Judging the intent of {} searches and keywords with {}: about {} tokens (rough estimate, --skip-intent avoids it)",
        texts.len(),
        selection.provider,
        estimate_tokens(texts, &input.business)
    );
    let dir = new_folder(&args.out)?;
    std::fs::create_dir_all(dir.join("transcripts"))?;
    let (events, rx) = EventSink::channel();
    let printer = tokio::spawn(pump(rx, format));
    let cfg = config(&args.agent, &dir);
    let judged = judge_and_save(
        texts,
        input,
        drivers.campaign,
        &events,
        &cfg,
        book,
        book_path,
    )
    .await;
    drop(events);
    printer.await.context("event printer stopped")?;
    report_judged(&judged?, &dir)?;
    Ok(dir)
}

/// Fails when no batch judged anything, and warns when some batches did not finish.
fn report_judged(judged: &Judged, dir: &Path) -> anyhow::Result<()> {
    if judged.labels.is_empty() {
        anyhow::bail!(
            "no search was judged: every batch failed (see {}). Check the provider, or run with --skip-intent",
            dir.join("transcripts").display()
        );
    }
    if judged.failed_batches > 0 {
        eprintln!(
            "warning: {} batches were not fully judged; their texts count as commercial until the next run",
            judged.failed_batches
        );
    }
    Ok(())
}

/// Runs the missions and saves the book after each batch that labeled something, so an
/// interrupted run keeps what it paid for. Returns the first save error, if any.
async fn judge_and_save(
    texts: &[String],
    input: &Input,
    driver: std::sync::Arc<dyn mads_core::agent::Driver>,
    events: &EventSink,
    cfg: &JudgeConfig,
    book: &mut IntentBook,
    book_path: &Path,
) -> anyhow::Result<Judged> {
    let mut saved: anyhow::Result<()> = Ok(());
    let judged = judge(texts, &input.business, driver, events, cfg, &mut |labels| {
        book.intents.extend(labels.clone());
        if saved.is_ok() && !labels.is_empty() {
            saved = book
                .save(book_path)
                .with_context(|| format!("cannot write {}", book_path.display()));
        }
    })
    .await;
    saved.map(|()| judged)
}

fn config(agent: &AgentArgs, dir: &Path) -> JudgeConfig {
    JudgeConfig {
        max_turns: agent.max_turns,
        mission_timeout: agent.mission_timeout,
        max_tokens: agent.max_tokens,
        mission_retries: agent.mission_retries,
        transcripts: Some(dir.join("transcripts")),
    }
}

fn summary(g: &Gaps, detail: &AccountDetail) -> String {
    let count = |path| g.products.iter().filter(|p| p.path == path).count();
    let approvable: usize = g.campaigns.iter().map(|c| c.product.len()).sum();
    let mut lines = vec![format!(
        "Products: {}. With open demand: {}. To watch: {}. Covered: {}. To approve in gaps.toml: {} (suggested campaigns: {}).",
        g.products.len(),
        count(GapPath::NewCampaign),
        count(GapPath::Watch),
        count(GapPath::Covered),
        approvable,
        g.campaigns.len()
    )];
    if g.unjudged > 0 {
        lines.push(format!(
            "{} searches and keywords were not judged and counted as commercial",
            g.unjudged
        ));
    }
    if detail.mixed_windows {
        lines.push(
            "warning: the reports cover different periods, their numbers do not add up".into(),
        );
    }
    for file in &detail.unknown_files {
        lines.push(format!("warning: not read, not a known report: {file}"));
    }
    lines.join("\n")
}
