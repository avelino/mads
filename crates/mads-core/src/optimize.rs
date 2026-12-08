//! `mads optimize`: a new run that starts from a finished one and the reports of its live account.
//! The missions run again with the reports in their tools, through the same `generate`.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    google::{Account, CampaignKind, Cents, ExportLayout, normalize, restore_held_ads},
    images::EDITOR_DIR,
    input::{App, ExportStatus, Guardrails, Input},
    perf::{
        AppEvents, Base, Live, LiveStatus, OutsideBudget, Performance, ReportInput, Scope,
        attach_app_events, digest, drift_since, read_table,
    },
    run::{PLATFORM_DIR, RunDir, saved_layout},
    workspace::{MissionStatus, Workspace},
};

mod scope;
#[cfg(test)]
mod scope_run_tests;

#[derive(Debug, thiserror::Error)]
pub enum OptimizeError {
    #[error("cannot read run {0}: {1}")]
    Base(String, String),
    #[error(
        "run has unfinished missions ({0}); finish it with `mads generate --resume <run-dir>` first"
    )]
    Unfinished(String),
    #[error("cannot read reports folder {0}: {1}")]
    Reports(String, String),
    #[error(
        "no Google Ads report in {dir}: export search terms, keywords or campaigns as CSV ({details})"
    )]
    NoReports { dir: String, details: String },
    #[error(
        "the account would spend {total} a day ({run} in the run and {outside} in enabled campaigns outside it) and guardrails.max_account_daily is {cap}: pass --daily-budget {room} or less, or --pause-outside-run to pause the ones that spend without converting, or --outside-budget <campaign>=<amount> to give one of them a lower budget"
    )]
    AccountCap {
        total: String,
        run: String,
        outside: String,
        cap: String,
        room: String,
    },
    #[error("{}", crate::perf::no_budget_message(names))]
    OutsideNoBudget { names: String },
    #[error("{}", crate::perf::no_campaigns_report_message())]
    NoCampaignsReport,
    #[error("--outside-budget {0}")]
    OutsideBudget(String),
    #[error("cannot read app events {0}: {1}")]
    AppEvents(String, String),
    /// A name of `--only-campaign` or `--only-group` the base run cannot resolve. A usage error.
    #[error("{0}")]
    Scope(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub struct Prepared {
    pub run_dir: PathBuf,
    pub performance: Performance,
}

/// What the command line changes in the input the new run copies from the base run. The live
/// baseline keeps the budgets and apps it runs with.
#[derive(Debug, Default)]
pub struct Overrides {
    /// Replaces the account budget of the new plan.
    pub daily_budget: Option<Cents>,
    /// Replaces the apps App campaigns promote.
    pub apps: Option<Vec<App>>,
    /// Replaces the status campaigns without a live status are exported with.
    pub export_status: Option<ExportStatus>,
    /// Replaces the most the advertiser pays for one conversion.
    pub target_cpa: Option<Cents>,
    /// Replaces the most the advertiser pays for one app install.
    pub target_cpi: Option<Cents>,
    /// Replaces the most the advertiser pays for one in-app action.
    pub target_cpa_in_app: Option<Cents>,
    /// CSV of the installs and in-app actions the advertiser's own analytics counted.
    pub app_events: Option<PathBuf>,
    /// Writes a `Paused` row for each enabled campaign outside the run that spends without
    /// converting. Without it the campaigns outside the run are left as they are.
    pub pause_outside_run: bool,
    /// The daily budget the import gives a campaign outside the run that keeps running. Guardrails
    /// count it in place of the live one.
    pub outside_budget: Vec<OutsideBudget>,
    /// The plan may change only the campaigns the account already has. Per call: not inherited
    /// from the base run.
    pub no_new_campaigns: bool,
    /// Replaces the `[guardrails]` of the base run. None keeps them.
    pub guardrails: Option<Guardrails>,
    /// `--only-campaign`: campaigns the run may change as a whole. With `only_groups`, everything
    /// else is left as it is. Without either, a scope of the base run is inherited. With one, it can only
    /// narrow that scope.
    pub only_campaigns: Vec<String>,
    /// `--only-group`: groups the run may change, as `Group` or `Campaign / Group`. Their campaign
    /// is left as it is.
    pub only_groups: Vec<String>,
}

/// Creates the optimization run under `out` and returns its directory. Nothing is written when
/// the base run or the reports are not usable.
pub fn prepare(
    base: &Path,
    reports: &Path,
    out: &Path,
    overrides: &Overrides,
) -> Result<Prepared, OptimizeError> {
    let shown = base.display().to_string();
    let old = Workspace::load(&base.join("workspace.json"))
        .map_err(|e| OptimizeError::Base(shown.clone(), e.to_string()))?;
    unfinished(&old)?;
    let files = read_reports(reports)?;
    let events = overrides
        .app_events
        .as_deref()
        .map(read_events)
        .transpose()?;
    // The digest reads the store of each App campaign, so it starts from the account that names them.
    let mut account = old.account.clone();
    // A rewrite the base run held back reached no file: the group still serves its old ad.
    // Drive-folders writes the planned Search ad whatever the hold said, so only App holds
    // are put back for it. A run with no saved layout restores everything.
    if let Some(l) = &old.live {
        let search_held = saved_layout(base) != Some(ExportLayout::DriveFolders);
        restore_held_ads(l, &old.input.guardrails, &mut account, search_held);
    }
    name_app_stores(&mut account, &old.input);
    // Everything outside the scope becomes outside the run: out of the plan, out of the baseline
    // and out of drift, so no file gets a row for it.
    let scope = effective_scope(&old, overrides)?;
    let mut base_account = old.account.clone();
    scope::filter(&mut account, &scope);
    scope::filter(&mut base_account, &scope);
    let mut performance = digest(&files, &account);
    performance.scope = scope;
    performance.keep_scope();

    let mut input = old.input.clone();
    if let Some(daily) = overrides.daily_budget {
        input.budget.daily = daily;
    }
    if let Some(guardrails) = &overrides.guardrails {
        input.guardrails = guardrails.clone();
    }
    if overrides.pause_outside_run {
        performance.pause_outside_run = performance
            .outside_blind()
            .into_iter()
            .map(|o| o.name.clone())
            .collect();
    }
    performance.no_new_campaigns = overrides.no_new_campaigns || !performance.scope.is_empty();
    performance.outside_budget = plan_outside_budgets(
        &overrides.outside_budget,
        &performance,
        &account,
        &input.guardrails,
    )?;
    // The plan sums to the budget and cannot change the campaigns outside the run, so no plan
    // could fix this one: stop before the missions spend tokens on it.
    check_account_cap(&input, &performance)?;

    let run = RunDir::create(out)?;
    copy_dir(&base.join("input"), &run.root().join("input"))?;
    let images = Path::new(PLATFORM_DIR).join(EDITOR_DIR).join("images");
    copy_dir(&base.join(&images), &run.root().join(&images))?;

    if let Some((file, events)) = &events {
        attach_app_events(&mut performance, &account, events);
        performance.app_events_file = Some(file.clone());
    }
    let mut ws = Workspace::new(input);
    // Before the budgets follow the live ones: drift compares them with what the base run exported.
    let exported = Base {
        account: &base_account,
        live: old.live.as_ref(),
        export_status: old.input.export.status,
    };
    performance.drift = drift_since(&exported, &performance, ws.input.budget.daily);
    follow_live_budgets(&mut account, &performance);
    ws.input.budget.target_cpa = overrides.target_cpa.or(ws.input.budget.target_cpa);
    ws.input.budget.target_cpi = overrides.target_cpi.or(ws.input.budget.target_cpi);
    ws.input.budget.target_cpa_in_app = overrides
        .target_cpa_in_app
        .or(ws.input.budget.target_cpa_in_app);
    if let Some(status) = overrides.export_status {
        ws.input.export.status = status;
    }
    if let Some(apps) = &overrides.apps {
        ws.input.apps = keep_goals(apps.clone(), &old.input.apps);
    }
    ws.input.logo = old.input.logo.as_deref().map(|logo| {
        Path::new(logo).strip_prefix(base).map_or_else(
            |_| logo.to_string(),
            |rel| run.root().join(rel).display().to_string(),
        )
    });
    ws.account = account.clone();
    ws.live = Some(Live {
        baseline: account,
        performance: performance.clone(),
    });
    ws.save(&run.workspace_path())?;
    Ok(Prepared {
        run_dir: run.root().to_path_buf(),
        performance,
    })
}

/// The scope of the new run: the one the flags name, else the one the base run had, so a run made
/// from a scoped run does not see the groups outside it as strays to pause. A base run that was
/// scoped has only its scope in its account, so a new scope can narrow it but not widen it: a group
/// the base run left out would look like a live group the plan dropped. Names are read against the
/// base run's account. The CLI calls this too, so it can refuse a scope before any run exists.
pub fn effective_scope(old: &Workspace, overrides: &Overrides) -> Result<Scope, OptimizeError> {
    let account = &old.account;
    let before = old
        .live
        .as_ref()
        .map(|l| l.performance.scope.clone())
        .unwrap_or_default();
    if overrides.only_campaigns.is_empty() && overrides.only_groups.is_empty() {
        return Ok(before);
    }
    let wider = |what: String, left_out: &str| {
        OptimizeError::Scope(format!(
            "{what}: the base run's scope ({}) leaves out '{left_out}', and a new --only-campaign or --only-group can only narrow that scope. Make a base run without the scope to widen it",
            before.describe()
        ))
    };
    let scope = scope::resolve(account, &overrides.only_campaigns, &overrides.only_groups)?;
    if before.is_empty() {
        return Ok(scope);
    }
    for c in &scope.campaigns {
        if !before.has_campaign(c) {
            return Err(wider(format!("--only-campaign '{c}'"), c));
        }
    }
    for g in &scope.groups {
        if !before.group_in(&g.campaign, &g.group) {
            return Err(wider(
                format!("--only-group '{} / {}'", g.campaign, g.group),
                &g.group,
            ));
        }
    }
    Ok(scope)
}

/// The campaigns `--outside-budget` names, each with the name the reports spell. A name must be a
/// campaign outside the run that still runs after the import: no other campaign has a budget to
/// change here.
fn plan_outside_budgets(
    requested: &[OutsideBudget],
    performance: &Performance,
    account: &Account,
    guardrails: &Guardrails,
) -> Result<Vec<OutsideBudget>, OptimizeError> {
    let mut planned: Vec<OutsideBudget> = Vec::new();
    for want in requested {
        let key = normalize(&want.name);
        let refuse = |why: &str| OptimizeError::OutsideBudget(format!("{}: {why}", want.name));
        if planned.iter().any(|p| normalize(&p.name) == key) {
            return Err(refuse("the campaign is named twice"));
        }
        if account.campaigns.iter().any(|c| normalize(&c.name) == key) {
            return Err(refuse(
                "the campaign is in the run, so the plan sets its budget",
            ));
        }
        if guardrails.locks_budget(&want.name) {
            return Err(refuse(
                "the campaign is in guardrails.lock_budget, so its budget is locked and --outside-budget cannot change it",
            ));
        }
        if performance.is_paused_outside(&want.name) {
            return Err(refuse(
                "--pause-outside-run pauses the campaign, so it spends nothing to budget",
            ));
        }
        let Some(found) = performance
            .outside
            .iter()
            .find(|o| normalize(&o.name) == key)
        else {
            return Err(refuse(
                "no campaign outside the run has this name in the reports",
            ));
        };
        match found.live_status {
            Some(LiveStatus::Paused) => {
                return Err(refuse(
                    "the campaign is paused in the reports, so it spends nothing to budget",
                ));
            }
            Some(LiveStatus::Removed) => {
                return Err(refuse(
                    "the campaign is removed in the reports, so it spends nothing to budget",
                ));
            }
            _ => {}
        }
        planned.push(OutsideBudget {
            name: found.name.clone(),
            daily: want.daily,
        });
    }
    Ok(planned)
}

/// E41 before the run exists: the budget of the plan plus what the enabled campaigns outside
/// the run spend stays under `guardrails.max_account_daily`.
fn check_account_cap(input: &Input, performance: &Performance) -> Result<(), OptimizeError> {
    let Some(cap) = input.guardrails.max_account_daily else {
        return Ok(());
    };
    if performance.campaigns_unread() {
        return Err(OptimizeError::NoCampaignsReport);
    }
    let unknown = performance.outside_without_budget();
    if !unknown.is_empty() {
        return Err(OptimizeError::OutsideNoBudget {
            names: unknown.join(", "),
        });
    }
    let (run, outside) = (input.budget.daily, performance.outside_enabled_daily());
    let total = Cents(run.0 + outside.0);
    if total <= cap {
        return Ok(());
    }
    let money = |c: Cents| c.format_budget(false);
    Err(OptimizeError::AccountCap {
        total: money(total),
        run: money(run),
        outside: money(outside),
        cap: money(cap),
        room: money(Cents(cap.0.saturating_sub(outside.0))),
    })
}

/// `--app` gives a store and an id and says nothing of what the app optimizes for: an app that
/// stays, same store and same id, keeps the goal it had.
fn keep_goals(mut apps: Vec<App>, old: &[App]) -> Vec<App> {
    for app in &mut apps {
        if let Some(was) = old.iter().find(|o| o.store == app.store && o.id == app.id) {
            app.optimize_for = was.optimize_for;
            app.conversion_action = was.conversion_action.clone();
        }
    }
    apps
}

/// A run made with one app leaves `app_store` empty on its App campaigns. The new run can have two
/// apps, so each live App campaign names the store it runs on and cannot be moved to the other.
fn name_app_stores(account: &mut Account, input: &Input) {
    let only = input.app_for(None).map(|a| a.store);
    for c in &mut account.campaigns {
        if c.kind == CampaignKind::AppInstalls && c.app_store.is_none() {
            c.app_store = only;
        }
    }
}

/// A budget changed in Google Ads after the import is the one the campaign ran with: caps and
/// the changes of the report start from it, not from what the base run exported.
fn follow_live_budgets(account: &mut Account, p: &Performance) {
    for c in &mut account.campaigns {
        let live = p.campaign(&c.name).and_then(|l| l.budget);
        if let Some(budget) = live.and_then(Cents::from_f64) {
            c.daily_budget = budget;
        }
    }
}

fn unfinished(ws: &Workspace) -> Result<(), OptimizeError> {
    let open: Vec<&str> = ws
        .missions
        .iter()
        .filter(|(_, m)| m.status != MissionStatus::Finished)
        .map(|(id, _)| id.as_str())
        .collect();
    if !open.is_empty() {
        return Err(OptimizeError::Unfinished(open.join(", ")));
    }
    if ws.account.campaigns.is_empty() {
        return Err(OptimizeError::Unfinished("plan".into()));
    }
    Ok(())
}

/// Every `.csv` of the folder, sorted by name. At least one must be a report mads knows.
fn read_reports(dir: &Path) -> Result<Vec<ReportInput>, OptimizeError> {
    let shown = dir.display().to_string();
    let entries =
        std::fs::read_dir(dir).map_err(|e| OptimizeError::Reports(shown.clone(), e.to_string()))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("csv")))
        .collect();
    paths.sort();
    let mut files = Vec::new();
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = std::fs::read(&p)?;
        files.push((name, read_table(&bytes)));
    }
    if !files.iter().any(|(_, t)| t.is_ok()) {
        let details = if files.is_empty() {
            "no .csv file".to_string()
        } else {
            files
                .iter()
                .filter_map(|(n, t)| t.as_ref().err().map(|e| format!("{n}: {e}")))
                .collect::<Vec<_>>()
                .join("; ")
        };
        return Err(OptimizeError::NoReports {
            dir: shown,
            details,
        });
    }
    Ok(files)
}

/// The app events file and its name.
fn read_events(path: &Path) -> Result<(String, AppEvents), OptimizeError> {
    let shown = path.display().to_string();
    let bytes =
        std::fs::read(path).map_err(|e| OptimizeError::AppEvents(shown.clone(), e.to_string()))?;
    let events = AppEvents::parse(&bytes).map_err(|e| OptimizeError::AppEvents(shown, e))?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok((name, events))
}

/// Copies a folder tree. A missing source copies nothing.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        google::{BidStrategy, Campaign, Cents, Intent},
        input::{AppStore, ExportStatus},
        perf::DriftKind,
        testutil,
        workspace::MissionState,
    };

    const REPORT: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Custo,Cliques,Impr.\nAtivada,Vinellu - Marca,\"10,00\",8,90\n";

    fn base_run(root: &Path, status: MissionStatus) -> PathBuf {
        let base = root.join("out").join("base");
        std::fs::create_dir_all(&base).unwrap();
        let run = RunDir::open(&base).unwrap();
        std::fs::write(run.root().join("input/business.toml"), "x").unwrap();
        let images = run.platform_dir().join("editor/images/marca");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("g-a.jpg"), b"jpg").unwrap();
        let mut ws = Workspace::new(testutil::input());
        ws.account.campaigns.push(Campaign {
            app_store: None,
            kind: Default::default(),
            asset_groups: Vec::new(),
            name: "Vinellu - Marca".into(),
            slug: "vinellu-marca".into(),
            intent: Intent::Brand,
            daily_budget: Cents(2000),
            bid_strategy: BidStrategy::ManualCpc,
            rationale: "r".into(),
            planned_ad_groups: Vec::new(),
            ad_groups: Vec::new(),
            negatives: Vec::new(),
            assets: None,
        });
        ws.missions.insert(
            "plan".into(),
            MissionState {
                status,
                ..Default::default()
            },
        );
        ws.save(&run.workspace_path()).unwrap();
        base
    }

    fn reports(root: &Path, files: &[(&str, &str)]) -> PathBuf {
        let dir = root.join("perf");
        std::fs::create_dir_all(&dir).unwrap();
        for (n, text) in files {
            std::fs::write(dir.join(n), text).unwrap();
        }
        dir
    }

    #[test]
    fn prepares_a_new_run_from_a_finished_one() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT), ("notes.txt", "skip me")]);
        let p = prepare(&base, &perf, &tmp.path().join("out"), &Overrides::default()).unwrap();
        assert_ne!(p.run_dir, base);
        assert!(p.run_dir.join("input/business.toml").exists());
        assert!(
            p.run_dir
                .join("google-ads/editor/images/marca/g-a.jpg")
                .exists()
        );
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert!(ws.missions.is_empty(), "every mission runs again");
        let live = ws.live.expect("live data");
        assert_eq!(live.baseline.campaigns.len(), 1);
        assert_eq!(ws.account, live.baseline);
        assert_eq!(live.performance.campaigns[0].metrics.clicks, 8);
        assert_eq!(p.performance.reports.len(), 1);
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert!(old.live.is_none(), "the base run is not touched");
    }

    /// The base run rewrote the ad of "tintos" while the group served `ads` ads (three: no room,
    /// one: room, held only with `only_findings`), so no file carried the rewrite: the account
    /// holds "Novo" and the live baseline "Velho".
    fn hold_a_rewrite(base: &Path, ads: usize, only_findings: bool) {
        use crate::{
            google::{AdGroup, BrandKit, Rsa},
            perf::{AdGroupPerf, AdPerf, AdText, CampaignPerf, LiveStatus},
        };
        let group = |headline: &str| AdGroup {
            name: "tintos".into(),
            main_keyword: String::new(),
            default_cpc: Cents(100),
            cpc_rationale: "r".into(),
            final_url: "https://vinellu.com/a".into(),
            keywords: Vec::new(),
            negatives: Vec::new(),
            rsa: Rsa {
                headlines: vec![headline.into()],
                descriptions: vec!["Desc".into()],
                ..Default::default()
            },
        };
        let ad = |id: &str, headline: &str| {
            let mut ad = AdPerf {
                id: id.into(),
                status: Some(LiveStatus::Enabled),
                headlines: vec![AdText {
                    text: headline.into(),
                    pin: None,
                }],
                ..Default::default()
            };
            (ad.metrics.impressions, ad.metrics.clicks) = (1_000, 10);
            ad
        };
        let path = RunDir::open(base).unwrap().workspace_path();
        let mut ws = Workspace::load(&path).unwrap();
        ws.input.guardrails.rewrite_only_on_findings = only_findings;
        let kit = BrandKit {
            headlines: Vec::new(),
            descriptions: Vec::new(),
            differentiators: Vec::new(),
        };
        let mut baseline = ws.account.clone();
        baseline.brand_kit = Some(kit.clone());
        baseline.campaigns[0].ad_groups.push(group("Velho"));
        ws.account.brand_kit = Some(kit);
        ws.account.campaigns[0].ad_groups.push(group("Novo"));
        ws.live = Some(Live {
            baseline,
            performance: Performance {
                campaigns: vec![CampaignPerf {
                    name: "Vinellu - Marca".into(),
                    live_status: Some(LiveStatus::Enabled),
                    ad_groups: vec![AdGroupPerf {
                        name: "tintos".into(),
                        ads: [("1", "Velho"), ("2", "Dois"), ("3", "Tres")]
                            .into_iter()
                            .take(ads)
                            .map(|(id, headline)| ad(id, headline))
                            .collect(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
        });
        ws.save(&path).unwrap();
    }

    #[test]
    fn a_rewrite_held_back_in_the_base_run_is_not_the_ad_the_next_run_starts_from() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        hold_a_rewrite(&base, 3, false);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let p = prepare(&base, &perf, &tmp.path().join("out"), &Overrides::default()).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        let headlines = &ws.account.campaigns[0].ad_groups[0].rsa.headlines;
        assert_eq!(headlines, &vec!["Velho".to_string()], "the ad that serves");
        assert_eq!(ws.account, ws.live.unwrap().baseline);
    }

    fn next_headlines(tmp: &Path, base: &Path, overrides: &Overrides) -> Vec<String> {
        let perf = reports(tmp, &[("c.csv", REPORT)]);
        let p = prepare(base, &perf, &tmp.join("out"), overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        ws.account.campaigns[0].ad_groups[0].rsa.headlines.clone()
    }

    #[test]
    fn a_rewrite_held_by_rewrite_only_on_findings_is_taken_back_for_the_next_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        hold_a_rewrite(&base, 1, true);
        let headlines = next_headlines(tmp.path(), &base, &Overrides::default());
        assert_eq!(headlines, vec!["Velho".to_string()], "the ad that serves");
        // The base run's key made the hold, so a `--guardrails` file that drops it changes nothing.
        let off = Overrides {
            guardrails: Some(crate::input::Guardrails::default()),
            ..Overrides::default()
        };
        let headlines = next_headlines(tmp.path(), &base, &off);
        assert_eq!(headlines, vec!["Velho".to_string()]);
    }

    fn save_layout(base: &Path, layout: Option<&str>) {
        let json = layout.map_or("{}".to_string(), |l| format!(r#"{{"layout":"{l}"}}"#));
        std::fs::write(base.join("run.json"), json).unwrap();
    }

    #[test]
    fn a_held_rewrite_exported_with_drive_folders_is_the_ad_the_next_run_starts_from() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        hold_a_rewrite(&base, 3, false);
        save_layout(&base, Some("drive-folders"));
        let headlines = next_headlines(tmp.path(), &base, &Overrides::default());
        assert_eq!(headlines, vec!["Novo".to_string()], "that layout wrote it");
    }

    #[test]
    fn a_held_rewrite_exported_in_the_bulk_layout_or_with_no_layout_is_taken_back() {
        for layout in [Some("bulk"), None] {
            let tmp = tempfile::tempdir().unwrap();
            let base = base_run(tmp.path(), MissionStatus::Finished);
            hold_a_rewrite(&base, 3, false);
            save_layout(&base, layout);
            let headlines = next_headlines(tmp.path(), &base, &Overrides::default());
            assert_eq!(headlines, vec!["Velho".to_string()], "{layout:?}");
        }
    }

    #[test]
    fn a_rewrite_in_a_group_with_room_is_kept_when_the_key_is_off() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        hold_a_rewrite(&base, 1, false);
        let headlines = next_headlines(tmp.path(), &base, &Overrides::default());
        assert_eq!(headlines, vec!["Novo".to_string()], "it ran as a test");
    }

    #[test]
    fn a_new_daily_budget_replaces_the_account_budget_only_in_the_new_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let kept = prepare(&base, &perf, &tmp.path().join("a"), &Overrides::default()).unwrap();
        let kept = Workspace::load(&kept.run_dir.join("workspace.json")).unwrap();
        let old_daily = kept.input.budget.daily;
        let p = prepare(
            &base,
            &perf,
            &tmp.path().join("b"),
            &Overrides {
                daily_budget: Some(Cents(50000)),
                ..Overrides::default()
            },
        )
        .unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.budget.daily, Cents(50000));
        assert_ne!(old_daily, Cents(50000));
        assert_eq!(
            ws.account.campaigns[0].daily_budget,
            Cents(2000),
            "live budget"
        );
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert_eq!(
            old.input.budget.daily, old_daily,
            "the base run is not touched"
        );
    }

    #[test]
    fn a_budget_changed_in_google_ads_is_the_budget_the_campaign_ran_with() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let report = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Custo,Cliques,Impr.\nAtivada,Vinellu - Marca,\"25,50\",\"10,00\",8,90\n";
        let perf = reports(tmp.path(), &[("c.csv", report)]);
        let p = prepare(&base, &perf, &tmp.path().join("b"), &Overrides::default()).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        let live = ws.live.unwrap();
        assert_eq!(live.baseline.campaigns[0].daily_budget, Cents(2550));
        assert_eq!(ws.account.campaigns[0].daily_budget, Cents(2550));
    }

    #[test]
    fn new_apps_replace_the_apps_of_the_new_run_only() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let apps = vec![
            App::installs(AppStore::GooglePlay, "com.vinellu.app"),
            App::installs(AppStore::AppStore, "6751919708"),
        ];
        let overrides = Overrides {
            apps: Some(apps.clone()),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.apps, apps);
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert!(old.input.apps.is_empty(), "the base run is not touched");
        let kept = prepare(&base, &perf, &tmp.path().join("c"), &Overrides::default()).unwrap();
        let kept = Workspace::load(&kept.run_dir.join("workspace.json")).unwrap();
        assert!(kept.input.apps.is_empty(), "no flag, the base apps stay");
    }

    #[test]
    fn new_targets_replace_the_targets_of_the_new_run_only() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let overrides = Overrides {
            target_cpa: Some(Cents(4000)),
            target_cpi: Some(Cents(250)),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.budget.target_cpa, Some(Cents(4000)));
        assert_eq!(ws.input.budget.target_cpi, Some(Cents(250)));
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert_eq!(
            old.input.budget.target_cpa, None,
            "the base run is not touched"
        );
        let kept = prepare(&base, &perf, &tmp.path().join("c"), &Overrides::default()).unwrap();
        let kept = Workspace::load(&kept.run_dir.join("workspace.json")).unwrap();
        assert_eq!(kept.input.budget.target_cpa, None, "no flag, none appears");
    }

    #[test]
    fn a_new_in_app_target_replaces_the_target_of_the_new_run_only() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let overrides = Overrides {
            target_cpa_in_app: Some(Cents(1250)),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.budget.target_cpa_in_app, Some(Cents(1250)));
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert_eq!(old.input.budget.target_cpa_in_app, None);
        let kept = prepare(&base, &perf, &tmp.path().join("c"), &Overrides::default()).unwrap();
        let kept = Workspace::load(&kept.run_dir.join("workspace.json")).unwrap();
        assert_eq!(kept.input.budget.target_cpa_in_app, None, "no flag, none");
    }

    const APP_REPORT: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Custo,Cliques,Impr.,Conversões\nAtivada,Vinellu - Marca,\"10,00\",8,90,\"0,00\"\nAtivada,Vinellu - App,\"300,00\",500,9000,\"2.400,00\"\n";
    const EVENTS: &str = "date,store,installs,in_app_actions\n2026-10-02,google_play,999,99\n2026-10-03,google_play,1000,50\n2026-10-05,google_play,1000,50\n";

    /// A base run whose account has a Google Play App campaign next to the Search one.
    fn base_run_with_app(root: &Path) -> PathBuf {
        let base = base_run(root, MissionStatus::Finished);
        let path = base.join("workspace.json");
        let mut old = Workspace::load(&path).unwrap();
        old.input.apps = vec![App::installs(AppStore::GooglePlay, "com.example.app")];
        let mut app = old.account.campaigns[0].clone();
        (app.name, app.slug) = ("Vinellu - App".into(), "vinellu-app".into());
        app.kind = crate::google::CampaignKind::AppInstalls;
        app.app_store = None;
        old.account.campaigns.push(app);
        old.save(&path).unwrap();
        base
    }

    #[test]
    fn app_events_reach_the_app_campaigns_of_their_store() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run_with_app(tmp.path());
        let perf = reports(tmp.path(), &[("c.csv", APP_REPORT)]);
        let events = tmp.path().join("events.csv");
        std::fs::write(&events, EVENTS).unwrap();
        let overrides = Overrides {
            app_events: Some(events),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        assert_eq!(p.performance.app_events_file.as_deref(), Some("events.csv"));
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        let live = ws.live.unwrap();
        let app = live.performance.campaign("Vinellu - App").unwrap();
        let app = app.app.as_ref().expect("app events");
        assert_eq!((app.app_installs_seen, app.in_app_actions), (2000.0, 100.0));
        assert_eq!(app.cost_per_in_app_action, Some(3.0));
        assert_eq!(app.store_vs_app_install_ratio, Some(1.2));
        let marca = live.performance.campaign("Vinellu - Marca").unwrap();
        assert!(marca.app.is_none());
    }

    #[test]
    fn without_app_events_the_performance_has_no_app_numbers() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run_with_app(tmp.path());
        let perf = reports(tmp.path(), &[("c.csv", APP_REPORT)]);
        let p = prepare(&base, &perf, &tmp.path().join("b"), &Overrides::default()).unwrap();
        assert_eq!(p.performance.app_events_file, None);
        assert!(p.performance.app_events_missing.is_empty());
        assert!(p.performance.campaigns.iter().all(|c| c.app.is_none()));
        let json = std::fs::read_to_string(p.run_dir.join("workspace.json")).unwrap();
        assert!(!json.contains("app_events") && !json.contains("target_cpa_in_app"));
    }

    #[test]
    fn an_unreadable_app_events_file_stops_before_anything_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run_with_app(tmp.path());
        let perf = reports(tmp.path(), &[("c.csv", APP_REPORT)]);
        let run = |path: PathBuf| {
            let overrides = Overrides {
                app_events: Some(path),
                ..Overrides::default()
            };
            prepare(&base, &perf, &tmp.path().join("new"), &overrides)
                .err()
                .unwrap()
                .to_string()
        };
        let err = run(tmp.path().join("nope.csv"));
        assert!(err.starts_with("cannot read app events"), "{err}");
        let bad = tmp.path().join("bad.csv");
        let text = "date,store,installs,in_app_actions\n2026-10-03,huawei,1,1\n";
        std::fs::write(&bad, text).unwrap();
        let err = run(bad);
        assert!(err.contains("unknown store 'huawei'"), "{err}");
        assert!(!tmp.path().join("new").exists(), "nothing is written");
    }

    #[test]
    fn the_app_flag_keeps_the_goal_of_an_app_that_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run_with_app(tmp.path());
        let path = base.join("workspace.json");
        let mut old = Workspace::load(&path).unwrap();
        old.input.apps[0].optimize_for = crate::input::AppGoal::InAppActions;
        old.input.apps[0].conversion_action = "Sign up".into();
        old.save(&path).unwrap();
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let apps = |play: &str| {
            Some(vec![
                App::installs(AppStore::GooglePlay, play),
                App::installs(AppStore::AppStore, "6751919708"),
            ])
        };
        let run = |name: &str, play: &str| {
            let overrides = Overrides {
                apps: apps(play),
                ..Overrides::default()
            };
            let p = prepare(&base, &perf, &tmp.path().join(name), &overrides).unwrap();
            Workspace::load(&p.run_dir.join("workspace.json"))
                .unwrap()
                .input
                .apps
        };
        let same = run("a", "com.example.app");
        assert_eq!(same[0].optimize_for, crate::input::AppGoal::InAppActions);
        assert_eq!(same[0].conversion_action, "Sign up");
        assert_eq!(same[1].optimize_for, crate::input::AppGoal::Installs);
        let other = run("b", "com.other.app");
        assert_eq!(other[0].optimize_for, crate::input::AppGoal::Installs);
        assert_eq!(other[0].conversion_action, "");
    }

    #[test]
    fn a_new_export_status_replaces_the_status_of_the_new_run_only() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let before = Workspace::load(&base.join("workspace.json"))
            .unwrap()
            .input
            .export
            .status;
        let want = match before {
            ExportStatus::Paused => ExportStatus::Enabled,
            ExportStatus::Enabled => ExportStatus::Paused,
        };
        let overrides = Overrides {
            export_status: Some(want),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.export.status, want);
        let old = Workspace::load(&base.join("workspace.json")).unwrap();
        assert_eq!(
            old.input.export.status, before,
            "the base run is not touched"
        );
        let kept = prepare(&base, &perf, &tmp.path().join("c"), &Overrides::default()).unwrap();
        let kept = Workspace::load(&kept.run_dir.join("workspace.json")).unwrap();
        assert_eq!(
            kept.input.export.status, before,
            "no flag, the status stays"
        );
    }

    #[test]
    fn a_live_app_campaign_keeps_the_store_of_the_run_it_came_from() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let path = base.join("workspace.json");
        let mut old = Workspace::load(&path).unwrap();
        old.input.apps = vec![App::installs(AppStore::GooglePlay, "com.vinellu.app")];
        let mut app = old.account.campaigns[0].clone();
        (app.name, app.slug) = ("Vinellu - App".into(), "vinellu-app".into());
        app.kind = crate::google::CampaignKind::AppInstalls;
        app.app_store = None;
        old.account.campaigns.push(app);
        old.save(&path).unwrap();
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let overrides = Overrides {
            apps: Some(vec![
                App::installs(AppStore::GooglePlay, "com.vinellu.app"),
                App::installs(AppStore::AppStore, "6751919708"),
            ]),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        let live = ws.live.unwrap();
        let store_of = |a: &crate::google::Account| {
            a.campaigns.iter().map(|c| c.app_store).collect::<Vec<_>>()
        };
        let want = vec![None, Some(AppStore::GooglePlay)];
        assert_eq!(
            store_of(&live.baseline),
            want,
            "the baseline names its store"
        );
        assert_eq!(store_of(&ws.account), want);
    }

    const OUTSIDE_REPORT: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Tipo de estratégia de lances,Custo,Cliques,Impr.,Conversões\nAtivada,Vinellu - Marca,\"30,00\",Maximizar conversões,\"10,00\",8,90,\"4,00\"\nAtivada,Antiga,\"50,00\",CPC manual,\"90,00\",150,3000,\"0,00\"\nPausada,Antiga pausada,\"50,00\",CPC manual,\"90,00\",150,3000,\"0,00\"\nRemovida,Antiga removida,\"50,00\",CPC manual,\"90,00\",150,3000,\"0,00\"\n";

    #[test]
    fn drift_is_measured_against_what_the_base_run_exported() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let overrides = Overrides {
            daily_budget: Some(Cents(5000)),
            ..Overrides::default()
        };
        let p = prepare(&base, &perf, &tmp.path().join("b"), &overrides).unwrap();
        let drift = &p.performance.drift;
        let budget = drift.campaigns.iter().any(|c| {
            c.name == "Vinellu - Marca"
                && matches!(&c.change, DriftKind::Budget { was, now } if *was == 20.0 && *now == 30.0)
        });
        assert!(budget, "{drift:?}");
        let bids = drift.campaigns.iter().any(
            |c| matches!(&c.change, DriftKind::BidStrategy { was, .. } if was == "Manual CPC"),
        );
        assert!(bids, "{drift:?}");
        // 30 and 50 are enabled and live: 160 percent of the 50 the new run is given.
        assert_eq!(drift.account_budget_pct, Some(160.0));
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.account.campaigns[0].daily_budget, Cents(3000), "live");
        assert_eq!(ws.live.unwrap().performance.drift, *drift);
    }

    #[test]
    fn a_report_that_matches_the_base_run_has_no_drift() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let p = prepare(&base, &perf, &tmp.path().join("b"), &Overrides::default()).unwrap();
        assert!(p.performance.drift.is_empty(), "{:?}", p.performance.drift);
        let json = std::fs::read_to_string(p.run_dir.join("workspace.json")).unwrap();
        assert!(!json.contains("\"drift\""), "an empty drift is not written");
    }

    #[test]
    fn pause_outside_run_lists_only_the_campaigns_that_spend_without_converting() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let run = |name: &str, pause_outside_run: bool| {
            let overrides = Overrides {
                pause_outside_run,
                ..Overrides::default()
            };
            let p = prepare(&base, &perf, &tmp.path().join(name), &overrides).unwrap();
            Workspace::load(&p.run_dir.join("workspace.json"))
                .unwrap()
                .live
                .unwrap()
                .performance
        };
        let kept = run("a", false);
        assert_eq!(kept.outside_blind().len(), 1, "still reported");
        assert!(
            kept.pause_outside_run.is_empty(),
            "no flag, nothing to pause"
        );
        let paused = run("b", true);
        assert_eq!(paused.pause_outside_run, ["Antiga"]);
    }

    fn capped(cents: u64) -> crate::input::Guardrails {
        crate::input::Guardrails {
            max_account_daily: Some(Cents(cents)),
            ..Default::default()
        }
    }

    fn with_cap(
        guardrails: Option<crate::input::Guardrails>,
        daily: Option<u64>,
        pause: bool,
    ) -> Overrides {
        Overrides {
            guardrails,
            daily_budget: daily.map(Cents),
            pause_outside_run: pause,
            ..Overrides::default()
        }
    }

    #[test]
    fn refuses_a_run_whose_account_would_pass_the_cap_before_it_creates_one() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        // 50 in the run and 50 in the enabled campaign outside it.
        let out = tmp.path().join("new");
        let err = prepare(
            &base,
            &perf,
            &out,
            &with_cap(Some(capped(9999)), None, false),
        )
        .err()
        .unwrap();
        assert!(matches!(err, OptimizeError::AccountCap { .. }), "{err}");
        let text = err.to_string();
        assert!(text.contains("--daily-budget 49.99"), "{text}");
        assert!(text.contains("--pause-outside-run"), "{text}");
        assert!(!out.exists(), "no run directory for a plan nobody can fix");

        let at = with_cap(Some(capped(10000)), None, false);
        assert!(
            prepare(&base, &perf, &out, &at).is_ok(),
            "at the cap is fine"
        );
    }

    #[test]
    fn a_smaller_budget_or_pausing_the_outside_campaign_clears_the_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let smaller = with_cap(Some(capped(9000)), Some(4000), false);
        assert!(prepare(&base, &perf, &tmp.path().join("a"), &smaller).is_ok());
        let paused = with_cap(Some(capped(6000)), None, true);
        assert!(prepare(&base, &perf, &tmp.path().join("b"), &paused).is_ok());
    }

    fn with_outside(specs: &[(&str, u64)]) -> Overrides {
        Overrides {
            outside_budget: specs
                .iter()
                .map(|(name, cents)| crate::perf::OutsideBudget {
                    name: (*name).into(),
                    daily: Cents(*cents),
                })
                .collect(),
            ..Overrides::default()
        }
    }

    #[test]
    fn an_outside_budget_counts_at_the_cap_and_is_saved_on_the_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        // 50 in the run and 15 outside, where the report says 50.
        let mut at = with_outside(&[("antiga", 1500)]);
        at.guardrails = Some(capped(6500));
        let out = tmp.path().join("new");
        let p = prepare(&base, &perf, &out, &at).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        let saved = ws.live.unwrap().performance.outside_budget;
        let want = crate::perf::OutsideBudget {
            name: "Antiga".into(),
            daily: Cents(1500),
        };
        assert_eq!(saved, [want], "the name as the report spells it");

        let without = with_cap(Some(capped(6500)), None, false);
        let err = prepare(&base, &perf, &tmp.path().join("b"), &without).err();
        assert!(
            matches!(err, Some(OptimizeError::AccountCap { .. })),
            "{err:?}"
        );

        let mut over = with_outside(&[("Antiga", 1500)]);
        over.guardrails = Some(capped(6499));
        let err = prepare(&base, &perf, &tmp.path().join("c"), &over)
            .err()
            .unwrap();
        let text = err.to_string();
        assert!(matches!(err, OptimizeError::AccountCap { .. }), "{text}");
        assert!(text.contains("and 15 in enabled"), "{text}");
        assert!(text.contains("--daily-budget 49.99"), "{text}");
    }

    #[test]
    fn the_cap_error_offers_an_outside_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let capped_run = with_cap(Some(capped(9999)), None, false);
        let err = prepare(&base, &perf, &tmp.path().join("a"), &capped_run)
            .err()
            .unwrap();
        assert!(err.to_string().contains("--outside-budget"), "{err}");
    }

    #[test]
    fn an_outside_budget_names_a_campaign_that_still_runs_outside_the_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let twice = with_outside(&[("antiga", 500), ("Antiga", 600)]);
        let mut paused = with_outside(&[("Antiga", 500)]);
        paused.pause_outside_run = true;
        let cases = [
            (
                "Nope",
                with_outside(&[("Nope", 500)]),
                "no campaign outside",
            ),
            (
                "Antiga pausada",
                with_outside(&[("Antiga pausada", 500)]),
                "paused in the reports",
            ),
            (
                "Antiga removida",
                with_outside(&[("Antiga removida", 500)]),
                "removed in the reports",
            ),
            (
                "vinellu - marca",
                with_outside(&[("vinellu - marca", 500)]),
                "is in the run",
            ),
            ("Antiga", paused, "--pause-outside-run"),
            ("Antiga", twice, "twice"),
        ];
        for (i, (name, overrides, why)) in cases.into_iter().enumerate() {
            let out = tmp.path().join(format!("new{i}"));
            let err = prepare(&base, &perf, &out, &overrides).err().unwrap();
            let text = err.to_string();
            assert!(matches!(err, OptimizeError::OutsideBudget(_)), "{text}");
            assert!(text.contains(name) && text.contains(why), "{name}: {text}");
            assert!(!out.exists(), "{name}: no run directory");
        }
    }

    #[test]
    fn an_outside_budget_is_refused_for_a_campaign_in_lock_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let list = crate::input::Guardrails {
            lock_budget: vec!["  antiga ".into()],
            ..Default::default()
        };
        let table = crate::input::Guardrails {
            lock_budget_at: [("ANTIGA".to_string(), Cents(5000))].into(),
            ..Default::default()
        };
        for (i, guardrails) in [list, table].into_iter().enumerate() {
            let mut at = with_outside(&[("Antiga", 1500)]);
            at.guardrails = Some(guardrails);
            let out = tmp.path().join(format!("new{i}"));
            let err = prepare(&base, &perf, &out, &at).err().unwrap();
            let text = err.to_string();
            assert!(matches!(err, OptimizeError::OutsideBudget(_)), "{text}");
            assert!(text.contains("Antiga"), "{text}");
            assert!(text.contains("guardrails.lock_budget"), "{text}");
            assert!(!out.exists(), "no run directory");
        }
    }

    #[test]
    fn a_lock_on_another_campaign_leaves_outside_budget_working() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let mut at = with_outside(&[("antiga", 1500)]);
        at.guardrails = Some(crate::input::Guardrails {
            lock_budget: vec!["Vinellu - Marca".into()],
            ..Default::default()
        });
        let p = prepare(&base, &perf, &tmp.path().join("new"), &at).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.live.unwrap().performance.outside_budget.len(), 1);
    }

    /// A report that is not a campaigns one: it says nothing of what the outside campaigns spend.
    const TERMS_ONLY: &str = "Relatório de termos de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nTermo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\nvinho malbec,Correspondência de frase,Nenhum,Vinellu - Marca,Uvas,5,106,\"5,85\",\"0,00\"\n";

    #[test]
    fn a_cap_with_no_campaigns_report_stops_the_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("t.csv", TERMS_ONLY)]);
        let out = tmp.path().join("new");
        let capped_run = with_cap(Some(capped(100_000)), None, false);
        let err = prepare(&base, &perf, &out, &capped_run).err().unwrap();
        let text = err.to_string();
        assert!(matches!(err, OptimizeError::NoCampaignsReport), "{text}");
        assert!(text.contains("Campaigns report"), "{text}");
        assert!(!out.exists(), "no run directory");

        let uncapped = with_cap(None, None, false);
        assert!(prepare(&base, &perf, &tmp.path().join("b"), &uncapped).is_ok());
    }

    #[test]
    fn an_outside_budget_answers_for_a_campaign_with_no_budget_in_the_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", &no_budget_report(false))]);
        let mut at = with_outside(&[("Antiga", 1000)]);
        at.guardrails = Some(capped(6000));
        assert!(prepare(&base, &perf, &tmp.path().join("a"), &at).is_ok());
    }

    /// `OUTSIDE_REPORT` with the budget of `Antiga` (or of `Antiga pausada`) left empty.
    fn no_budget_report(paused_one: bool) -> String {
        let row = if paused_one {
            "Pausada,Antiga pausada,"
        } else {
            "Ativada,Antiga,"
        };
        OUTSIDE_REPORT.replace(&format!("{row}\"50,00\""), row)
    }

    #[test]
    fn an_enabled_outside_campaign_with_no_budget_stops_a_capped_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", &no_budget_report(false))]);
        let out = tmp.path().join("new");
        let err = prepare(
            &base,
            &perf,
            &out,
            &with_cap(Some(capped(100_000)), None, false),
        )
        .err()
        .unwrap();
        assert!(
            matches!(err, OptimizeError::OutsideNoBudget { .. }),
            "{err}"
        );
        let text = err.to_string();
        assert!(text.contains("Antiga"), "{text}");
        assert!(text.contains("budget column"), "{text}");
        assert!(text.contains("--pause-outside-run"), "{text}");
        assert!(!out.exists(), "no run directory");
    }

    #[test]
    fn no_budget_is_fine_with_no_cap_for_a_paused_campaign_or_one_the_flag_pauses() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let blind = reports(tmp.path(), &[("c.csv", &no_budget_report(false))]);
        let uncapped = with_cap(None, None, false);
        assert!(prepare(&base, &blind, &tmp.path().join("a"), &uncapped).is_ok());

        let tmp2 = tempfile::tempdir().unwrap();
        let paused_one = reports(tmp2.path(), &[("c.csv", &no_budget_report(true))]);
        let capped_run = with_cap(Some(capped(100_000)), None, false);
        assert!(prepare(&base, &paused_one, &tmp.path().join("b"), &capped_run).is_ok());

        let pause = with_cap(Some(capped(100_000)), None, true);
        assert!(prepare(&base, &blind, &tmp.path().join("c"), &pause).is_ok());
    }

    #[test]
    fn the_guardrails_of_the_base_run_apply_and_the_flag_replaces_them() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let path = base.join("workspace.json");
        let mut old = Workspace::load(&path).unwrap();
        old.input.guardrails = capped(9000);
        old.save(&path).unwrap();
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        let none = Overrides::default();
        let err = prepare(&base, &perf, &tmp.path().join("a"), &none).err();
        assert!(
            matches!(err, Some(OptimizeError::AccountCap { .. })),
            "{err:?}"
        );

        let looser = with_cap(Some(capped(12000)), None, false);
        let p = prepare(&base, &perf, &tmp.path().join("b"), &looser).unwrap();
        let ws = Workspace::load(&p.run_dir.join("workspace.json")).unwrap();
        assert_eq!(ws.input.guardrails, capped(12000));
    }

    #[test]
    fn refuses_an_unfinished_run() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Pending);
        let perf = reports(tmp.path(), &[("c.csv", REPORT)]);
        let err = prepare(&base, &perf, &tmp.path().join("out"), &Overrides::default())
            .err()
            .unwrap();
        assert!(
            err.to_string().contains("unfinished missions (plan)"),
            "{err}"
        );
    }

    #[test]
    fn refuses_a_folder_without_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("x.csv", "foo,bar\n1,2\n")]);
        let err = prepare(&base, &perf, &tmp.path().join("new"), &Overrides::default())
            .err()
            .unwrap();
        assert!(
            err.to_string().contains("x.csv: no known report header"),
            "{err}"
        );
        assert!(!tmp.path().join("new").exists(), "nothing is written");
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let err = prepare(
            &base,
            &empty,
            &tmp.path().join("new"),
            &Overrides::default(),
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("no .csv file"), "{err}");
    }

    #[test]
    fn a_missing_base_run_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let err = prepare(
            &tmp.path().join("nope"),
            tmp.path(),
            tmp.path(),
            &Overrides::default(),
        )
        .err()
        .unwrap();
        assert!(err.to_string().starts_with("cannot read run"), "{err}");
    }

    #[test]
    fn no_new_campaigns_is_kept_in_the_run_and_resume_reads_it() {
        let tmp = tempfile::tempdir().unwrap();
        let base = base_run(tmp.path(), MissionStatus::Finished);
        let perf = reports(tmp.path(), &[("c.csv", OUTSIDE_REPORT)]);
        for on in [true, false] {
            let out = tmp.path().join(format!("new-{on}"));
            let o = Overrides {
                no_new_campaigns: on,
                ..Overrides::default()
            };
            let prepared = prepare(&base, &perf, &out, &o).unwrap();
            assert_eq!(prepared.performance.no_new_campaigns, on);
            let ws = Workspace::load(&prepared.run_dir.join("workspace.json")).unwrap();
            let live = ws.live.as_ref().unwrap();
            assert_eq!(live.performance.no_new_campaigns, on);
            let spec = crate::mission::plan_mission_for(
                &ws.input,
                true,
                live.performance.no_new_campaigns,
            );
            assert_eq!(spec.system.contains("no_new_campaigns"), on);
            let raw = std::fs::read_to_string(prepared.run_dir.join("workspace.json")).unwrap();
            assert_eq!(
                raw.contains("\"no_new_campaigns\""),
                on,
                "off is not written"
            );
        }
    }
}
