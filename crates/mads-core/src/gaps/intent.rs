//! What a search or a keyword is for, judged by a model in small batches and kept in a book so a
//! later `mads gaps` judges only the new texts.
//!
//! Only commercial texts count: a search for a product's phone number is not demand for a
//! campaign, and a keyword for it covers nothing. A text the book does not know counts as
//! commercial, so a run without a model, or past `--max-judged`, keeps the old behavior.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    agent::{Driver, DriverCtx, MissionOutcome, MissionReport, MissionSpec, TokenBudget},
    events::{Event, EventSink},
    google::normalize,
    input::Business,
    tools::{ToolHost, ToolOutput, ToolSpec, parse_args, schema::schema_for},
    usage::Usage,
};

const PROMPT: &str = include_str!("../../prompts/gaps-intent.md");
/// Texts per mission: a list the model reads at once and labels in a few calls.
pub const INTENT_BATCH: usize = 150;
/// Texts named in the `UNLABELED` error.
const NAMED_MAX: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchIntent {
    Commercial,
    Navigational,
    Informational,
}

/// Judged texts by `normalize`d text. Saved as JSON next to the gaps folders.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IntentBook {
    pub intents: BTreeMap<String, SearchIntent>,
}

impl IntentBook {
    pub fn get(&self, text: &str) -> Option<SearchIntent> {
        self.intents.get(&normalize(text)).copied()
    }

    /// True unless the book says the text is not commercial.
    pub fn counts(&self, text: &str) -> bool {
        !matches!(
            self.get(text),
            Some(SearchIntent::Navigational | SearchIntent::Informational)
        )
    }

    /// A missing file is an empty book. A file that is not a book is an error: overwriting it
    /// would lose what was paid for.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Writes `<path>.tmp` then renames it over the book, like `Workspace::save`, so a run
    /// stopped mid-save leaves the previous book whole.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        std::fs::write(&tmp, text + "\n")?;
        std::fs::rename(&tmp, path)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LabelArgs {
    /// One label per text, each text exactly as listed.
    pub labels: Vec<Label>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub text: String,
    pub intent: SearchIntent,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishArgs {}

/// The tools of one batch: it accepts labels for its own texts only.
pub struct IntentTools {
    texts: BTreeSet<String>,
    labels: Mutex<BTreeMap<String, SearchIntent>>,
    finished: AtomicBool,
}

impl IntentTools {
    pub fn new(texts: &[String]) -> Self {
        Self {
            texts: texts.iter().map(|t| normalize(t)).collect(),
            labels: Mutex::new(BTreeMap::new()),
            finished: AtomicBool::new(false),
        }
    }

    pub fn labels(&self) -> BTreeMap<String, SearchIntent> {
        self.labels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Every label is checked before any is kept: a failed call changes nothing.
    fn label(&self, args: LabelArgs) -> ToolOutput {
        if args.labels.is_empty() {
            return ToolOutput::fail("EMPTY", "labels is empty: send at least one label");
        }
        let unknown: Vec<&str> = args
            .labels
            .iter()
            .filter(|l| !self.texts.contains(&normalize(&l.text)))
            .map(|l| l.text.as_str())
            .collect();
        if !unknown.is_empty() {
            return ToolOutput::fail(
                "UNKNOWN_TEXT",
                format!(
                    "not in the list, copy each text exactly: {}",
                    unknown.join(" | ")
                ),
            );
        }
        let mut kept = self.labels.lock().unwrap_or_else(PoisonError::into_inner);
        for l in args.labels {
            kept.insert(normalize(&l.text), l.intent);
        }
        let left = self.texts.len() - kept.len();
        ToolOutput::ok(
            json!({"labeled": kept.len(), "left": left}),
            &[],
            format!("{} labeled, {left} left", kept.len()),
        )
    }

    fn finish(&self) -> ToolOutput {
        let kept = self.labels();
        let missing: Vec<&str> = self
            .texts
            .iter()
            .filter(|t| !kept.contains_key(*t))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            let named: Vec<&str> = missing.iter().take(NAMED_MAX).copied().collect();
            return ToolOutput::fail(
                "UNLABELED",
                format!(
                    "{} texts have no label yet, such as: {}",
                    missing.len(),
                    named.join(" | ")
                ),
            );
        }
        self.finished.store(true, Ordering::SeqCst);
        ToolOutput::ok(json!({}), &[], "finished")
    }
}

#[async_trait]
impl ToolHost for IntentTools {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "label_intents".into(),
                description: "Label texts of the list with their intent: commercial, navigational or informational. Copy each text exactly. A later label of the same text replaces the earlier one.".into(),
                input_schema: schema_for::<LabelArgs>(),
            },
            ToolSpec {
                name: "finish".into(),
                description: "End the mission once every text of the list has a label.".into(),
                input_schema: schema_for::<FinishArgs>(),
            },
        ]
    }

    async fn call(&self, name: &str, args: Value) -> ToolOutput {
        match name {
            "label_intents" => match parse_args::<LabelArgs>(args) {
                Ok(a) => self.label(a),
                Err(e) => e,
            },
            "finish" => match parse_args::<FinishArgs>(args) {
                Ok(_) => self.finish(),
                Err(e) => e,
            },
            other => ToolOutput::fail(
                "UNKNOWN_TOOL",
                format!("'{other}' is not a tool of this mission"),
            ),
        }
    }

    fn finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }
}

/// How the judging missions run.
#[derive(Debug, Clone)]
pub struct JudgeConfig {
    pub max_turns: usize,
    pub mission_timeout: std::time::Duration,
    pub max_tokens: u64,
    pub mission_retries: u32,
    pub transcripts: Option<std::path::PathBuf>,
}

/// What the missions judged. A batch whose mission failed keeps the labels it gave.
#[derive(Debug, Default)]
pub struct Judged {
    pub labels: BTreeMap<String, SearchIntent>,
    pub usage: Usage,
    pub failed_batches: usize,
}

/// The mission of one batch: the business, then the texts as a JSON list.
pub fn mission(index: usize, business: &Business, texts: &[String]) -> MissionSpec {
    let list = serde_json::to_string_pretty(texts).unwrap_or_default();
    MissionSpec {
        id: format!("gaps:intent-{index}"),
        system: PROMPT.into(),
        user: format!(
            "Business: {}. {}\n\nLabel these {} texts:\n{list}",
            business.name,
            business.description,
            texts.len()
        ),
        web_search: false,
    }
}

/// A rough count of the tokens judging `texts` takes: each batch is read about three times (the
/// list, a label call, `finish`) and every text is written back once with its label. Agent CLIs
/// add their own overhead. For the line printed before the missions start, not a limit.
pub fn estimate_tokens(texts: &[String], business: &Business) -> u64 {
    let read: usize = texts
        .chunks(INTENT_BATCH)
        .enumerate()
        .map(|(i, b)| mission(i + 1, business, b).user.len() + PROMPT.len())
        .sum();
    let written: usize = texts.iter().map(|t| t.len() + 30).sum();
    ((read * 3 + written) / 4) as u64
}

/// Judges `texts` in batches of `INTENT_BATCH`, one mission each, until the token ceiling.
pub async fn judge(
    texts: &[String],
    business: &Business,
    driver: Arc<dyn Driver>,
    events: &EventSink,
    cfg: &JudgeConfig,
    on_batch: &mut dyn FnMut(&BTreeMap<String, SearchIntent>),
) -> Judged {
    let budget = Arc::new(TokenBudget::new(cfg.max_tokens));
    let mut judged = Judged::default();
    for (i, batch) in texts.chunks(INTENT_BATCH).enumerate() {
        if budget.exceeded() {
            judged.failed_batches += 1;
            continue;
        }
        let spec = mission(i + 1, business, batch);
        let (labels, usage, ok) = run_batch(&spec, batch, &driver, events, cfg, &budget).await;
        on_batch(&labels);
        judged.labels.extend(labels);
        judged.usage.add(&usage);
        if !ok {
            judged.failed_batches += 1;
        }
    }
    judged
}

async fn run_batch(
    spec: &MissionSpec,
    batch: &[String],
    driver: &Arc<dyn Driver>,
    events: &EventSink,
    cfg: &JudgeConfig,
    budget: &Arc<TokenBudget>,
) -> (BTreeMap<String, SearchIntent>, Usage, bool) {
    let tools = Arc::new(IntentTools::new(batch));
    let mut usage = Usage::default();
    for attempt in 1..=1 + cfg.mission_retries {
        if budget.exceeded() {
            break;
        }
        events.emit(Event::MissionStarted {
            mission: spec.id.clone(),
            attempt,
        });
        let report = attempt_once(spec, tools.clone(), driver, events, cfg, budget).await;
        usage.add(&report.usage);
        let ok = tools.finished();
        let reason = match (&report.outcome, ok) {
            (_, true) => None,
            (MissionOutcome::Failed(r), _) => Some(r.clone()),
            (MissionOutcome::BudgetExceeded, _) => Some("token budget exceeded".into()),
            (MissionOutcome::Finished, _) => Some("ended without finish".into()),
        };
        events.emit(Event::MissionFinished {
            mission: spec.id.clone(),
            ok,
            reason,
        });
        if ok {
            return (tools.labels(), usage, true);
        }
    }
    (tools.labels(), usage, false)
}

async fn attempt_once(
    spec: &MissionSpec,
    tools: Arc<IntentTools>,
    driver: &Arc<dyn Driver>,
    events: &EventSink,
    cfg: &JudgeConfig,
    budget: &Arc<TokenBudget>,
) -> MissionReport {
    let ctx = DriverCtx {
        events: events.clone(),
        max_turns: cfg.max_turns,
        budget: budget.clone(),
        transcripts: cfg.transcripts.clone(),
    };
    tokio::time::timeout(cfg.mission_timeout, driver.run_mission(spec, tools, &ctx))
        .await
        .unwrap_or_else(|_| MissionReport {
            outcome: MissionOutcome::Failed("timeout".into()),
            usage: Usage::default(),
            turns: 0,
        })
}
