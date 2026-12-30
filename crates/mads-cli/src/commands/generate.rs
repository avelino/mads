use std::{path::Path, sync::Arc};

use anyhow::Context;
use mads_core::{
    alongside::{AlongsideOptions, alongside_workspace, unchecked_warning},
    events::EventSink,
    gaps::read_toml,
    google::{Cents, ExportLayout},
    input::{ExportStatus, Input, load_input, parse_input_toml},
    optimize::read_reports,
    run::{Drivers, RunConfig, RunDir, generate},
    workspace::Workspace,
};
use mads_providers::{WebClient, build_drivers, build_image_model, preflight};

use crate::{
    cli::{CliError, GenerateArgs, Layout, RunArgs, StatusArg, usage},
    render::{Format, pump},
};

/// Copies the inputs into the run directory so the run can be audited later.
pub(crate) fn snapshot(run: &RunDir, business: &Path) -> anyhow::Result<()> {
    let dest = run.root().join("input");
    std::fs::copy(business, dest.join("business.toml"))
        .context("could not copy business.toml into the run")?;
    let text = std::fs::read_to_string(business)?;
    if let Ok(file) = parse_input_toml(&text)
        && let Some(rel) = file.catalog_file
    {
        let src = business
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&rel);
        let name = Path::new(&rel).file_name().unwrap_or_default();
        std::fs::copy(&src, dest.join(name)).context("could not copy the catalog into the run")?;
    }
    Ok(())
}

/// Copies the logo into `<run>/input/` and points the input at the copy, so the run stays whole
/// when the original moves. A resumed run already points into its own directory. The stored path is
/// absolute even when `--out` is relative, because the run is read later from another folder.
fn snapshot_logo(run_dir: &Path, input: &mut Input) -> anyhow::Result<()> {
    let Some(src) = input.logo.clone() else {
        return Ok(());
    };
    let dest = std::path::absolute(
        run_dir.join("input").join(
            Path::new(&src)
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new("logo.png")),
        ),
    )
    .context("could not resolve the logo path")?;
    let from = std::path::absolute(&src).context("could not resolve the logo path")?;
    if from != dest {
        std::fs::copy(&from, &dest).context("could not copy the logo into the run")?;
    }
    input.logo = Some(dest.display().to_string());
    Ok(())
}

/// Reads what the run needs without touching the disk: a resumed run keeps the input it started with.
fn load_input_for(args: &GenerateArgs) -> anyhow::Result<Input> {
    if let Some(dir) = &args.resume {
        let ws = Workspace::load(&dir.join("workspace.json")).map_err(|e| CliError {
            code: 1,
            message: format!("cannot resume {}: {e}", dir.display()),
        })?;
        return Ok(ws.input);
    }
    let path = args
        .business
        .as_deref()
        .ok_or_else(|| usage("business.toml is required"))?;
    load_input(path).map_err(|e| usage(e.to_string()))
}

/// The run directory to write to. A fresh run gets a snapshot of its inputs.
fn prepare_run_dir(args: &GenerateArgs) -> anyhow::Result<std::path::PathBuf> {
    if let Some(dir) = &args.resume {
        return Ok(dir.clone());
    }
    let run = RunDir::create(&args.run.out).context("could not create the run directory")?;
    if let Some(business) = args.business.as_deref() {
        snapshot(&run, business)?;
    }
    Ok(run.root().to_path_buf())
}

/// Drivers and the image model for `input`, with every provider problem found before a run starts.
/// `existing` are the image kinds whose campaigns a base run already has (optimize): their pictures
/// are reused, so `campaigns.formats` asking for them needs no image model.
pub(crate) async fn drivers_for(
    args: &RunArgs,
    input: &Input,
    existing: &[mads_core::google::CampaignKind],
) -> anyhow::Result<Drivers> {
    let selection = args.agent.selection();
    let mut drivers = build_drivers(&selection).map_err(|e| usage(e.to_string()))?;
    drivers.image = build_image_model(&args.image_provider, args.image_model.as_deref())
        .map_err(|e| usage(e.to_string()))?;
    if drivers.image.is_none()
        && let Some(f) = input
            .formats
            .iter()
            .find(|f| f.has_images() && !existing.contains(f))
    {
        return Err(usage(format!(
            "campaigns.formats asks for {} and there is no image model: set OPENAI_API_KEY or GEMINI_API_KEY, or pick one with --image-provider",
            f.label()
        )));
    }
    preflight(&selection)
        .await
        .map_err(|e| usage(e.to_string()))?;
    Ok(drivers)
}

/// Runs the missions in `run_dir` and prints progress. Returns the exit code.
/// `layout` is the CSV set to write, already resolved by the caller (`None` is bulk).
pub(crate) async fn execute(
    args: &RunArgs,
    layout: Option<ExportLayout>,
    input: Input,
    drivers: Drivers,
    run_dir: std::path::PathBuf,
    format: Format,
) -> anyhow::Result<i32> {
    let selection = args.agent.selection();
    let mut cfg = RunConfig::new(args.out.clone());
    cfg.run_dir = Some(run_dir);
    cfg.parallel = args.parallel;
    cfg.max_turns = args.agent.max_turns;
    cfg.mission_timeout = args.agent.mission_timeout;
    cfg.max_tokens = args.agent.max_tokens;
    cfg.mission_retries = args.agent.mission_retries;
    cfg.max_ad_groups = args.max_ad_groups;
    cfg.skip_url_check = args.skip_url_check;
    cfg.layout = layout;
    cfg.max_images = args.max_images;
    cfg.provider = selection.provider;
    cfg.model = selection.model;

    let web = Arc::new(WebClient::new().context("could not start the HTTP client")?);
    let (events, rx) = EventSink::channel();
    let printer = tokio::spawn(pump(rx, format));
    let result = generate(input, drivers, web, cfg, events).await;
    printer.await.context("event printer stopped")?;
    Ok(result?.exit_code)
}

/// `--alongside`: the workspace with its campaigns fixed from gaps.toml, checked before a run
/// directory exists. Every problem is a usage error (exit 2).
fn alongside_workspace_for(args: &GenerateArgs, reports: &Path) -> anyhow::Result<Workspace> {
    if args.run.layout == Some(Layout::DriveFolders) {
        return Err(usage(
            "--alongside does not work with --layout drive-folders: the package has no Maximize clicks column (E17), so leave --layout out",
        ));
    }
    let input = load_input_for(args)?;
    let files = read_reports(reports).map_err(|e| usage(e.to_string()))?;
    let gaps_path = args
        .gaps
        .as_deref()
        .ok_or_else(|| usage("--alongside needs --gaps"))?;
    let text = std::fs::read_to_string(gaps_path)
        .map_err(|e| usage(format!("cannot read {}: {e}", gaps_path.display())))?;
    let gaps = read_toml(&text).map_err(|e| usage(format!("{}: {e}", gaps_path.display())))?;
    let daily = args
        .daily_budget
        .and_then(Cents::from_f64)
        .ok_or_else(|| usage("--daily-budget must be greater than 0 with at most 2 decimals"))?;
    let opts = AlongsideOptions {
        daily_budget: daily,
        status: args.status.map_or(ExportStatus::Paused, StatusArg::core),
        max_ad_groups: args.run.max_ad_groups,
    };
    alongside_workspace(input, &files, &gaps, &opts).map_err(|e| usage(e.to_string()))
}

/// `generate --alongside`: the run starts from a saved workspace, so `generate` loads it and runs
/// the brand kit mission, then one mission per campaign.
async fn run_alongside(args: GenerateArgs, reports: &Path, format: Format) -> anyhow::Result<i32> {
    let mut ws = alongside_workspace_for(&args, reports)?;
    if let Some(w) = ws
        .live
        .as_ref()
        .and_then(|l| unchecked_warning(&l.performance))
    {
        eprintln!("{w}");
    }
    let drivers = drivers_for(&args.run, &ws.input, &[]).await?;
    let run_dir = prepare_run_dir(&args)?;
    snapshot_logo(&run_dir, &mut ws.input)?;
    ws.save(&run_dir.join("workspace.json"))
        .context("could not write workspace.json")?;
    let input = ws.input.clone();
    execute(
        &args.run,
        args.run.layout.map(Layout::core),
        input,
        drivers,
        run_dir,
        format,
    )
    .await
}

pub async fn run(args: GenerateArgs, format: Format) -> anyhow::Result<i32> {
    if let Some(reports) = args.alongside.clone() {
        return run_alongside(args, &reports, format).await;
    }
    // Everything that can be wrong with the inputs fails here, before a run directory exists.
    let mut input = load_input_for(&args)?;
    if !input.apps.is_empty()
        && !input.formats.is_empty()
        && !input
            .formats
            .contains(&mads_core::google::CampaignKind::AppInstalls)
    {
        eprintln!(
            "note: business.toml has [app] but [campaigns] formats leaves out \"app_installs\": no App campaign will be planned"
        );
    }
    let drivers = drivers_for(&args.run, &input, &[]).await?;
    let run_dir = prepare_run_dir(&args)?;
    if args.resume.is_none() {
        snapshot_logo(&run_dir, &mut input)?;
    }
    execute(
        &args.run,
        args.run.layout.map(Layout::core),
        input,
        drivers,
        run_dir,
        format,
    )
    .await
}
