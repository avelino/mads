use std::{path::PathBuf, time::Duration};

use clap::{Args, Parser, Subcommand};
use mads_providers::ProviderSelection;

use crate::render::Format;

#[derive(Parser)]
#[command(
    name = "mads",
    version,
    about = "Generate Google Ads campaigns from a business description"
)]
pub struct Cli {
    /// Output format. `auto` picks github on GitHub Actions, pretty on a terminal, plain otherwise.
    #[arg(
        long,
        global = true,
        env = "MADS_FORMAT",
        value_enum,
        default_value = "auto"
    )]
    pub format: Format,
    /// Log to stderr: -v for info, -vv for debug.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    #[command(subcommand)]
    pub command: Command,
}

// Parsed once at startup, so the size difference between variants costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
pub enum Command {
    /// Study a website with an agent and draft business.toml, catalog.csv and research.md for review.
    Init(InitArgs),
    /// Generate campaigns and the Google Ads bulk upload CSVs from business.toml.
    Generate(GenerateArgs),
    /// Optimize a finished run that is live in Google Ads, from the reports exported there.
    Optimize(OptimizeArgs),
    /// Validate and export a finished run again, without calling any model.
    Export(ExportArgs),
    /// Find the catalog products people search for that no keyword of the live account reaches,
    /// from the reports exported there. A model judges what the searches are for unless
    /// --skip-intent is given. Nothing is created in the account.
    Gaps(GapsArgs),
    /// List the providers and whether each one is ready.
    Providers,
}

#[derive(Args)]
pub struct InitArgs {
    /// Website to read. The agent only requests pages on this host.
    #[arg(long)]
    pub from_url: String,
    /// Daily budget in the account currency. The site does not say how much you want to spend.
    #[arg(long)]
    pub daily_budget: f64,
    /// ISO 4217 code, such as BRL or USD.
    #[arg(long)]
    pub currency: String,
    /// Where business.toml, catalog.csv and research.md are written.
    #[arg(long, default_value = ".")]
    pub out_dir: PathBuf,
    /// Catalog items the agent may add.
    #[arg(long, default_value_t = 50)]
    pub catalog_limit: usize,
    /// Overwrite existing files.
    #[arg(long)]
    pub force: bool,
    /// Keep the agent off the web: it learns from the site only. Agent CLIs search the web by default.
    #[arg(long)]
    pub no_web_search: bool,
    /// Advertise only the offer of --from-url (a route, a product line), not the whole business.
    #[arg(long)]
    pub focus: bool,
    /// visibility, profitability, need, or a path to a strategy .md file. Without it the plan agent spreads the budget by expected return.
    #[arg(long)]
    pub strategy: Option<String>,
    /// Product page to push, on the same site as --from-url. Repeat for more. Replaces the products of the strategy.
    #[arg(long = "product", value_name = "URL", requires = "strategy")]
    pub products: Vec<String>,
    /// How many products the agent picks when no --product is given. Replaces the strategy's top.
    #[arg(long, requires = "strategy")]
    pub top: Option<u32>,
    #[command(flatten)]
    pub agent: AgentArgs,
}

#[derive(Args)]
pub struct GenerateArgs {
    /// Path to business.toml.
    #[arg(required_unless_present = "resume")]
    pub business: Option<PathBuf>,
    /// Run directory to resume: only the missions that are not finished run again.
    #[arg(long)]
    pub resume: Option<PathBuf>,
    /// Folder with the Google Ads reports of a live account: campaigns (with paused and removed
    /// ones), keywords and search terms. With it the run builds only the products approved in
    /// --gaps, in new Search campaigns next to the live ones, and changes nothing that runs.
    #[arg(long, requires_all = ["business", "gaps", "daily_budget"], conflicts_with = "resume")]
    pub alongside: Option<PathBuf>,
    /// gaps.toml written by `mads gaps`, with approved = true on the products to build.
    #[arg(long, requires = "alongside")]
    pub gaps: Option<PathBuf>,
    /// Daily budget of the new campaigns of --alongside, in the account currency. The live
    /// campaigns keep theirs.
    #[arg(long, requires = "alongside")]
    pub daily_budget: Option<f64>,
    /// Status of the campaigns of --alongside: paused (default) or enabled.
    #[arg(long, value_enum, requires = "alongside")]
    pub status: Option<StatusArg>,
    #[command(flatten)]
    pub run: RunArgs,
}

#[derive(Args)]
pub struct GapsArgs {
    /// Path to business.toml. Its catalog holds the products, by name and aliases.
    pub business: PathBuf,
    /// Folder with the CSV reports exported from Google Ads: keywords and search terms, both required.
    #[arg(long)]
    pub reports: PathBuf,
    /// Directory where the gaps-<date> folder with gaps.md and gaps.toml is created. The intents
    /// a model judged are kept in gaps-intent.json here, so a later run judges only new texts.
    #[arg(long, default_value = "out")]
    pub out: PathBuf,
    /// Do not ask a model what the searches and keywords are for. Texts already in
    /// gaps-intent.json keep their intent, the others count as commercial.
    #[arg(long)]
    pub skip_intent: bool,
    /// Most searches and keywords judged in one run, the most clicked first. The rest count as
    /// commercial until a later run judges them.
    #[arg(long, default_value_t = 2000)]
    pub max_judged: usize,
    #[command(flatten)]
    pub agent: AgentArgs,
}

#[derive(Args)]
pub struct OptimizeArgs {
    /// Finished run directory whose account is live in Google Ads. It is not changed.
    pub run_dir: PathBuf,
    /// Folder with the CSV reports exported from Google Ads: search terms, keywords, campaigns, ad groups, assets.
    #[arg(long)]
    pub reports: PathBuf,
    /// New daily budget of the whole account, in its currency. Without it the base run's budget stays.
    #[arg(long)]
    pub daily_budget: Option<f64>,
    /// App to promote, as <store>=<id>, such as google_play=com.example.app or app_store=6751919708.
    /// Repeat it for one app per store. It replaces the apps of the base run, which has the ones
    /// business.toml had when it was generated. Without it they stay.
    #[arg(long = "app", value_name = "STORE=ID")]
    pub apps: Vec<String>,
    /// Status of the campaigns that are not in the account yet: paused or enabled. Campaigns already
    /// in the account that the plan keeps are exported enabled, and the import turns them on. It
    /// replaces the export.status of the base run, which has the one business.toml had when it was
    /// generated. Without it the base run's status stays.
    #[arg(long, value_enum)]
    pub status: Option<StatusArg>,
    /// The most you pay for one conversion, in the account currency. The plan holds each campaign to
    /// it. Without it the base run's target stays, and without one there is none.
    #[arg(long)]
    pub target_cpa: Option<f64>,
    /// The most you pay for one app install, in the account currency. App campaigns are judged by it.
    #[arg(long)]
    pub target_cpi: Option<f64>,
    /// The most you pay for one in-app action such as a sign-up, in the account currency. With
    /// --app-events, App campaigns are judged by it instead of --target-cpi. Without it the base
    /// run's target stays, and without one there is none.
    #[arg(long)]
    pub target_cps: Option<f64>,
    /// CSV your product analytics exports, with the columns date, store (google_play or app_store),
    /// installs and in_app_actions. It gives each App campaign the installs the app saw and the
    /// in-app actions they led to.
    #[arg(long, value_name = "CSV")]
    pub app_events: Option<PathBuf>,
    /// Pause, in the import, each enabled campaign outside the run that spends without converting:
    /// 100 clicks or more, or over 10 percent of the account cost, and no conversion while the
    /// account converts. Without it campaigns outside the run are left as they are. A removed
    /// campaign is never touched.
    #[arg(long)]
    pub pause_outside_run: bool,
    /// Change only the campaigns the account already has. A plan with a new campaign is refused
    /// (E45), and the budget left under the daily budget stays unused. The mode is kept in the run,
    /// so --resume keeps it, and an optimize run made from this one does not inherit it.
    #[arg(long)]
    pub no_new_campaigns: bool,
    /// Limit the run to this whole campaign: nothing outside the campaigns named by --only-campaign
    /// and --only-group gets a row in any file. The others are treated as outside the run, so
    /// --outside-budget and --pause-outside-run are the only way one of them gets a row. A plan that
    /// takes over a campaign outside the scope is refused (E47). Repeat the flag for more campaigns.
    /// The scope is kept in the run, and an optimize run made from it inherits it when no --only-campaign
    /// or --only-group is given. It implies --no-new-campaigns.
    #[arg(long, value_name = "NAME")]
    pub only_campaign: Vec<String>,
    /// Limit the run to this ad group or asset group, as `Group` or `Campaign / Group`. Its campaign
    /// stays as it is: no campaign row, status, budget, bid strategy or campaign negatives are
    /// written, and a plan that changes them or lists another group of the campaign is refused
    /// (E47). Needs the Editor file, so --layout drive-folders refuses it, also for a group scope
    /// inherited from the base run. Repeat the flag for more
    /// groups. See --only-campaign.
    #[arg(long, value_name = "NAME")]
    pub only_group: Vec<String>,
    /// Give a campaign outside the run that keeps running a new daily budget, as `CAMPAIGN=AMOUNT`
    /// in the account currency. The cap of guardrails.max_account_daily (E41) counts this amount in
    /// place of the live one, and the import changes only the budget of the campaign. The name is
    /// split at the last `=`, must be a campaign of the reports outside the run that is not paused
    /// or removed, and cannot be one that --pause-outside-run pauses. Repeat the flag for more
    /// campaigns.
    #[arg(long, value_name = "CAMPAIGN=AMOUNT")]
    pub outside_budget: Vec<String>,
    /// business.toml, or any TOML file with a `[guardrails]` table: the limits the plan may not
    /// cross (a daily cap for the whole account, campaigns that get no budget raise, locked budgets,
    /// locked final URLs and networks). It replaces the guardrails of the base run, which has the ones
    /// business.toml had when it was generated. Without it they stay. It also replaces the
    /// `[guardrails]` of --business.
    #[arg(long, value_name = "TOML")]
    pub guardrails: Option<PathBuf>,
    /// A newer business.toml, loaded like `mads generate` loads it (catalog, strategy, logo and apps
    /// are read relative to the file). It is the input of the new run in place of the one the base
    /// run kept, while the account of the base run stays the baseline and its scope stays. The
    /// flags above still win over it. A file with no `[guardrails]` keeps the base run's. A bad file
    /// exits 2 before a run directory exists.
    #[arg(long, value_name = "TOML")]
    pub business: Option<PathBuf>,
    #[command(flatten)]
    pub run: RunArgs,
}

/// Value of `--status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum StatusArg {
    Paused,
    Enabled,
}

impl StatusArg {
    pub fn core(self) -> mads_core::input::ExportStatus {
        match self {
            StatusArg::Paused => mads_core::input::ExportStatus::Paused,
            StatusArg::Enabled => mads_core::input::ExportStatus::Enabled,
        }
    }
}

/// Flags shared by the commands that run missions.
#[derive(Args)]
pub struct RunArgs {
    /// Directory where run directories are created.
    #[arg(long, default_value = "out")]
    pub out: PathBuf,
    /// Campaign missions that run at the same time.
    #[arg(long, default_value_t = 4)]
    pub parallel: usize,
    /// Do not request the final and sitelink URLs.
    #[arg(long)]
    pub skip_url_check: bool,
    /// Ad groups allowed in the whole account.
    #[arg(long, default_value_t = 50)]
    pub max_ad_groups: usize,
    /// Image model for Performance Max and Demand Gen: auto, gemini, openai or none.
    /// auto picks gemini when GEMINI_API_KEY is set, then openai when OPENAI_API_KEY is set.
    #[arg(long, env = "MADS_IMAGE_PROVIDER", default_value = "auto")]
    pub image_provider: String,
    /// Image model name, such as gemini-2.5-flash-image or gpt-image-2.
    #[arg(long, env = "MADS_IMAGE_MODEL")]
    pub image_model: Option<String>,
    /// New images allowed in one run. Every image costs money.
    #[arg(long, default_value_t = 40)]
    pub max_images: usize,
    /// File set to write. `bulk` is files 1 to 5 in `google-ads/bulk/` plus the Editor file. `drive-folders` is the local Search automation package.
    /// Without it `generate` writes `bulk` and `optimize` keeps the base run's layout.
    #[arg(long, value_enum)]
    pub layout: Option<Layout>,
    #[command(flatten)]
    pub agent: AgentArgs,
}

/// Which Google Ads file set `generate`, `optimize` and `export` write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Layout {
    /// Files 1 to 5 in `google-ads/bulk/`, `editor/account.csv` and, when an App or Demand Gen ad
    /// is replaced, `editor/pause-old-ads.csv`.
    Bulk,
    /// The Search automation package in `google-ads/automation/`, saved locally for Google Sheets.
    DriveFolders,
}

impl Layout {
    pub fn core(self) -> mads_core::google::ExportLayout {
        match self {
            Layout::Bulk => mads_core::google::ExportLayout::Bulk,
            Layout::DriveFolders => mads_core::google::ExportLayout::DriveFolders,
        }
    }
}

#[derive(Args)]
pub struct ExportArgs {
    /// Run directory with a finished run.
    pub run_dir: PathBuf,
    /// Do not request the final and sitelink URLs.
    #[arg(long)]
    pub skip_url_check: bool,
    /// Ad groups allowed in the whole account.
    #[arg(long, default_value_t = 50)]
    pub max_ad_groups: usize,
    /// File set to write. `bulk` is files 1 to 5 in `google-ads/bulk/` plus the Editor file. `drive-folders` is the local Search automation package.
    /// Without it a run keeps the layout it was last written with, and a new run is `bulk`.
    #[arg(long, value_enum)]
    pub layout: Option<Layout>,
}

#[derive(Args)]
pub struct AgentArgs {
    /// anthropic, openai, gemini, openrouter, groq, deepseek, xai, ollama, openai-compat, claude-cli, codex-cli or gemini-cli.
    #[arg(long, env = "MADS_PROVIDER")]
    pub provider: Option<String>,
    #[arg(long, env = "MADS_MODEL")]
    pub model: Option<String>,
    /// Model for the plan mission only.
    #[arg(long, env = "MADS_PLAN_MODEL")]
    pub plan_model: Option<String>,
    /// Endpoint for openai-compat.
    #[arg(long, env = "MADS_BASE_URL")]
    pub base_url: Option<String>,
    /// Turns allowed per mission.
    #[arg(long, default_value_t = 40)]
    pub max_turns: usize,
    /// Time allowed per mission, such as 90s, 15m or 2h.
    #[arg(long, default_value = "15m", value_parser = parse_duration)]
    pub mission_timeout: Duration,
    /// Input plus output tokens allowed in the whole run. 0 disables the limit.
    #[arg(long, default_value_t = 6_000_000)]
    pub max_tokens: u64,
    /// Extra attempts for a mission that fails.
    #[arg(long, default_value_t = 1)]
    pub mission_retries: u32,
    /// JSON script for the hidden `replay` provider.
    #[arg(long, hide = true)]
    pub script: Option<PathBuf>,
}

impl AgentArgs {
    pub fn selection(&self) -> ProviderSelection {
        ProviderSelection {
            provider: self.provider.clone().unwrap_or_default(),
            model: self.model.clone(),
            plan_model: self.plan_model.clone(),
            base_url: self.base_url.clone(),
            script: self.script.clone(),
        }
    }
}

/// `90s`, `15m`, `2h` or bare seconds. Zero is rejected.
pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let t = text.trim();
    let (digits, unit) = match t.char_indices().last() {
        Some((i, c @ ('s' | 'm' | 'h'))) => (&t[..i], c),
        _ => (t, 's'),
    };
    let n: u64 = digits
        .parse()
        .map_err(|_| format!("'{text}' is not a duration (use 90s, 15m or 2h)"))?;
    if n == 0 {
        return Err("duration must be greater than 0".into());
    }
    let secs = match unit {
        'h' => n * 3600,
        'm' => n * 60,
        _ => n,
    };
    Ok(Duration::from_secs(secs))
}

/// An error that decides the process exit code.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct CliError {
    pub code: i32,
    pub message: String,
}

/// Exit code 2: the input or the flags are wrong.
pub fn usage(message: impl Into<String>) -> anyhow::Error {
    CliError {
        code: 2,
        message: message.into(),
    }
    .into()
}

pub fn exit_code_of(e: &anyhow::Error) -> i32 {
    e.downcast_ref::<CliError>().map_or(1, |c| c.code)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    fn arg_help(sub: &str, arg: &str) -> Option<String> {
        use clap::CommandFactory;
        let cmd = Cli::command();
        let sub = cmd.find_subcommand(sub).expect("subcommand");
        let arg = sub
            .get_arguments()
            .find(|a| a.get_id() == arg)
            .expect("argument");
        arg.get_help().map(|h| h.to_string())
    }

    #[test]
    fn export_skip_url_check_has_help() {
        let help = arg_help("export", "skip_url_check");
        assert!(help.is_some_and(|h| !h.is_empty()));
    }

    #[test]
    fn optimize_status_help_matches_editor_behavior() {
        let help = arg_help("optimize", "status").unwrap_or_default();
        assert!(help.contains("not in the account yet"), "{help}");
        assert!(!help.contains("keep the status they have"), "{help}");
    }

    #[test]
    fn durations_accept_units_and_default_to_seconds() {
        assert_eq!(parse_duration("30s"), Ok(Duration::from_secs(30)));
        assert_eq!(parse_duration("15m"), Ok(Duration::from_secs(900)));
        assert_eq!(parse_duration("2h"), Ok(Duration::from_secs(7200)));
        assert_eq!(parse_duration("90"), Ok(Duration::from_secs(90)));
        assert_eq!(parse_duration(" 5m "), Ok(Duration::from_secs(300)));
    }

    #[test]
    fn durations_reject_garbage_and_zero() {
        for bad in ["", "m", "abc", "-5s", "0", "0m", "1.5h", "10x"] {
            assert!(parse_duration(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn generate_defaults_match_the_spec() {
        let cli = Cli::try_parse_from(["mads", "generate", "b.toml"]).unwrap();
        let Command::Generate(g) = cli.command else {
            panic!("expected generate")
        };
        assert_eq!(g.business.as_deref(), Some(std::path::Path::new("b.toml")));
        let g = g.run;
        assert_eq!(g.out, std::path::PathBuf::from("out"));
        assert_eq!(
            (g.parallel, g.max_ad_groups, g.skip_url_check),
            (4, 50, false)
        );
        assert_eq!(
            (
                g.agent.max_turns,
                g.agent.max_tokens,
                g.agent.mission_retries
            ),
            (40, 6_000_000, 1)
        );
        assert_eq!(g.agent.mission_timeout, Duration::from_secs(900));
    }

    #[test]
    fn generate_needs_a_file_unless_resuming() {
        assert!(Cli::try_parse_from(["mads", "generate"]).is_err());
        assert!(Cli::try_parse_from(["mads", "generate", "--resume", "out/x"]).is_ok());
    }

    #[test]
    fn global_flags_work_after_the_subcommand() {
        let cli =
            Cli::try_parse_from(["mads", "generate", "b.toml", "--format", "json", "-vv"]).unwrap();
        assert_eq!(cli.format, Format::Json);
        assert_eq!(cli.verbose, 2);
    }

    #[test]
    fn selection_carries_the_agent_flags() {
        let cli = Cli::try_parse_from([
            "mads",
            "generate",
            "b.toml",
            "--provider",
            "ollama",
            "--model",
            "m",
            "--plan-model",
            "p",
            "--base-url",
            "http://x",
        ])
        .unwrap();
        let Command::Generate(g) = cli.command else {
            panic!()
        };
        let sel = g.run.agent.selection();
        assert_eq!(
            (
                sel.provider.as_str(),
                sel.model.as_deref(),
                sel.plan_model.as_deref(),
                sel.base_url.as_deref()
            ),
            ("ollama", Some("m"), Some("p"), Some("http://x"))
        );
    }

    #[test]
    fn optimize_takes_the_targets() {
        let cli = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "perf",
            "--target-cpa",
            "40",
            "--target-cpi",
            "2.5",
        ])
        .unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!((o.target_cpa, o.target_cpi), (Some(40.0), Some(2.5)));
    }

    #[test]
    fn optimize_takes_the_in_app_target_and_the_app_events_file() {
        let cli = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "perf",
            "--target-cps",
            "12.5",
            "--app-events",
            "events.csv",
        ])
        .unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!(o.target_cps, Some(12.5));
        assert_eq!(o.app_events, Some(std::path::PathBuf::from("events.csv")));
        let cli = Cli::try_parse_from(["mads", "optimize", "out/x", "--reports", "perf"]).unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!((o.target_cps, o.app_events), (None, None));
    }

    #[test]
    fn optimize_outside_budget_repeats_and_keeps_the_text_as_given() {
        let cli = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "perf",
            "--outside-budget",
            "Old=15",
            "--outside-budget",
            "A=B: c=20.5",
        ])
        .unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!(o.outside_budget, ["Old=15", "A=B: c=20.5"]);
        let help = arg_help("optimize", "outside_budget").unwrap_or_default();
        assert!(help.contains("E41"), "{help}");
    }

    #[test]
    fn optimize_no_new_campaigns_is_a_flag_off_by_default() {
        let parse = |extra: &[&str]| {
            let mut v = vec!["mads", "optimize", "out/x", "--reports", "perf"];
            v.extend(extra);
            let Command::Optimize(o) = Cli::try_parse_from(v).unwrap().command else {
                panic!("expected optimize")
            };
            o
        };
        assert!(!parse(&[]).no_new_campaigns);
        assert!(parse(&["--no-new-campaigns"]).no_new_campaigns);
        let help = arg_help("optimize", "no_new_campaigns").unwrap_or_default();
        assert!(help.contains("E45"), "{help}");
    }

    #[test]
    fn optimize_only_campaign_and_only_group_repeat_and_combine() {
        let parse = |extra: &[&str]| {
            let mut v = vec!["mads", "optimize", "out/x", "--reports", "perf"];
            v.extend(extra);
            let Command::Optimize(o) = Cli::try_parse_from(v).unwrap().command else {
                panic!("expected optimize")
            };
            o
        };
        let none = parse(&[]);
        assert!(none.only_campaign.is_empty() && none.only_group.is_empty());
        let o = parse(&[
            "--only-campaign",
            "Shop - Search",
            "--only-campaign",
            "Shop - App",
            "--only-group",
            "Shop / Wines / Rose",
            "--only-group",
            "Discover wines",
        ]);
        assert_eq!(o.only_campaign, ["Shop - Search", "Shop - App"]);
        assert_eq!(o.only_group, ["Shop / Wines / Rose", "Discover wines"]);
        for arg in ["only_campaign", "only_group"] {
            let help = arg_help("optimize", arg).unwrap_or_default();
            assert!(help.contains("E47"), "{arg}: {help}");
        }
        let missing = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "p",
            "--only-group",
        ]);
        assert!(missing.is_err(), "the flag needs a name");
    }

    #[test]
    fn optimize_status_takes_paused_or_enabled() {
        let parse = |v: &str| {
            Cli::try_parse_from([
                "mads",
                "optimize",
                "out/x",
                "--reports",
                "perf",
                "--status",
                v,
            ])
        };
        let Command::Optimize(o) = parse("enabled").unwrap().command else {
            panic!("expected optimize")
        };
        assert_eq!(o.status, Some(StatusArg::Enabled));
        assert!(parse("paused").is_ok());
        assert!(parse("live").is_err());
    }

    #[test]
    fn optimize_needs_a_run_and_a_reports_folder() {
        assert!(Cli::try_parse_from(["mads", "optimize", "out/x"]).is_err());
        assert!(Cli::try_parse_from(["mads", "optimize", "--reports", "perf"]).is_err());
        let cli = Cli::try_parse_from(["mads", "optimize", "out/x", "--reports", "perf"]).unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!(o.run_dir, std::path::PathBuf::from("out/x"));
        assert_eq!(o.reports, std::path::PathBuf::from("perf"));
        assert_eq!((o.run.parallel, o.run.max_ad_groups), (4, 50));
        assert_eq!(o.daily_budget, None);
        assert!(o.apps.is_empty());
        assert_eq!((o.status, o.target_cpa, o.target_cpi), (None, None, None));
        let cli = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "perf",
            "--daily-budget",
            "500",
        ])
        .unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!(o.daily_budget, Some(500.0));
        let cli = Cli::try_parse_from([
            "mads",
            "optimize",
            "out/x",
            "--reports",
            "perf",
            "--app",
            "google_play=com.vinellu.app",
            "--app",
            "app_store=6751919708",
        ])
        .unwrap();
        let Command::Optimize(o) = cli.command else {
            panic!("expected optimize")
        };
        assert_eq!(
            o.apps,
            ["google_play=com.vinellu.app", "app_store=6751919708"]
        );
    }

    #[test]
    fn layout_is_optional_and_accepts_drive_folders() {
        let cli = Cli::try_parse_from(["mads", "generate", "b.toml"]).unwrap();
        let Command::Generate(g) = cli.command else {
            panic!("expected generate")
        };
        assert_eq!(g.run.layout, None);
        let cli = Cli::try_parse_from(["mads", "generate", "b.toml", "--layout", "drive-folders"])
            .unwrap();
        let Command::Generate(g) = cli.command else {
            panic!("expected generate")
        };
        assert_eq!(g.run.layout, Some(Layout::DriveFolders));
        assert!(Cli::try_parse_from(["mads", "export", "out/x", "--layout", "nope"]).is_err());
        let cli =
            Cli::try_parse_from(["mads", "export", "out/x", "--layout", "drive-folders"]).unwrap();
        let Command::Export(e) = cli.command else {
            panic!("expected export")
        };
        assert_eq!(e.layout, Some(Layout::DriveFolders));
        let cli = Cli::try_parse_from(["mads", "export", "out/x"]).unwrap();
        let Command::Export(e) = cli.command else {
            panic!("expected export")
        };
        assert_eq!(e.layout, None);
    }

    #[test]
    fn unknown_flags_are_usage_errors() {
        assert!(Cli::try_parse_from(["mads", "generate", "b.toml", "--nope"]).is_err());
    }

    #[test]
    fn cli_error_carries_its_exit_code() {
        let e = usage("bad input");
        assert_eq!(exit_code_of(&e), 2);
        assert_eq!(exit_code_of(&anyhow::anyhow!("boom")), 1);
    }
}
