use std::path::Path;

use mads_core::{
    google::{Cents, ExportLayout},
    input::{Guardrails, Input, apps_from_specs, load_input, parse_guardrails_toml},
    optimize::{BusinessFile, OptimizeError, Overrides, effective_scope, prepare},
    perf::{DRIFT_SOURCE, OutsideBudget, Performance, Scope},
    run::RunDir,
    run::saved_layout,
    workspace::Workspace,
};

use crate::{
    cli::{CliError, Layout, OptimizeArgs, StatusArg},
    commands::generate::{drivers_for, execute, snapshot},
    render::Format,
};

pub async fn run(args: OptimizeArgs, format: Format) -> anyhow::Result<i32> {
    let base = Workspace::load(&args.run_dir.join("workspace.json")).map_err(|e| CliError {
        code: 1,
        message: format!("cannot read run {}: {e}", args.run_dir.display()),
    })?;
    let money = |flag: &str, v: Option<f64>| {
        v.map(|v| {
            Cents::from_f64(v).ok_or_else(|| CliError {
                code: 2,
                message: format!("{flag} must be greater than 0 with at most 2 decimals"),
            })
        })
        .transpose()
    };
    let daily = money("--daily-budget", args.daily_budget)?;
    let target_cpa = money("--target-cpa", args.target_cpa)?;
    let target_cpi = money("--target-cpi", args.target_cpi)?;
    let target_cpa_in_app = money("--target-cps", args.target_cps)?;
    let outside_budget = outside_budgets(&args.outside_budget)?;
    let apps = (!args.apps.is_empty())
        .then(|| apps_from_specs(&args.apps))
        .transpose()
        .map_err(|e| CliError {
            code: 2,
            message: e.to_string(),
        })?;
    // A bad file stops here, before a run directory exists. Its input replaces the base run's
    // wherever the base input was read below: the guardrails default budget and the image formats.
    let business = args.business.as_deref().map(read_business).transpose()?;
    let input = business.as_ref().map_or(&base.input, |b| &b.input);
    let guardrails = args
        .guardrails
        .as_deref()
        .map(|file| read_guardrails(file, daily.unwrap_or(input.budget.daily)))
        .transpose()?;
    // An explicit --layout wins; without it the new run keeps the base run's layout.
    let layout = args
        .run
        .layout
        .map(Layout::core)
        .or_else(|| saved_layout(&args.run_dir));
    let overrides = Overrides {
        business,
        daily_budget: daily,
        apps,
        export_status: args.status.map(StatusArg::core),
        target_cpa,
        target_cpi,
        target_cpa_in_app,
        app_events: args.app_events,
        pause_outside_run: args.pause_outside_run,
        no_new_campaigns: args.no_new_campaigns,
        outside_budget,
        guardrails,
        only_campaigns: args.only_campaign,
        only_groups: args.only_group,
    };
    // The same resolution `prepare` uses, so a scope inherited from the base run is refused here,
    // before a run directory exists and before any mission spends tokens.
    refuse_only_group_in_drive_folders(&overrides.only_groups, layout)?;
    let scope = effective_scope(&base, &overrides).map_err(optimize_error)?;
    refuse_inherited_group_scope_in_drive_folders(&scope, layout)?;
    let input = overrides
        .business
        .as_ref()
        .map_or(&base.input, |b| &b.input);
    let existing: Vec<_> = base.account.campaigns.iter().map(|c| c.kind).collect();
    let drivers = drivers_for(&args.run, input, &existing).await?;
    let prepared =
        prepare(&args.run_dir, &args.reports, &args.run.out, &overrides).map_err(optimize_error)?;
    if let Some(file) = &args.business {
        // The run keeps the file it was made from, and the catalog next to it, like `generate` does.
        let run = RunDir::open(&prepared.run_dir)?;
        snapshot(&run, file)?;
    }
    eprintln!("{}", summary(&prepared.performance));
    if let Some(w) = mads_core::alongside::unchecked_warning(&prepared.performance) {
        eprintln!("{w}");
    }
    let ws = Workspace::load(&prepared.run_dir.join("workspace.json"))?;
    execute(
        &args.run,
        layout,
        ws.input,
        drivers,
        prepared.run_dir,
        format,
    )
    .await
}

/// A name that resolves to nothing, or to two things, is a usage error like a bad flag value, and
/// so is a flag an alongside base run refuses.
fn optimize_error(e: OptimizeError) -> CliError {
    CliError {
        code: if matches!(e, OptimizeError::Scope(_) | OptimizeError::AlongsideFlag(_)) {
            2
        } else {
            1
        },
        message: e.to_string(),
    }
}

/// The drive-folders package writes a campaign as a whole, so it cannot change one group alone.
fn refuse_only_group_in_drive_folders(
    only_groups: &[String],
    layout: Option<ExportLayout>,
) -> Result<(), CliError> {
    if only_groups.is_empty() || layout != Some(ExportLayout::DriveFolders) {
        return Ok(());
    }
    Err(CliError {
        code: 2,
        message: "--only-group does not work with the drive-folders layout: it cannot change one group without its campaign. Use --layout bulk, or --only-campaign to limit the run to whole campaigns".into(),
    })
}

/// The same refusal for the scope the effective resolution returns. With no --only flag in this
/// call the scope comes from the base run, which `prepare` would only refuse (E47) after the
/// missions had run.
fn refuse_inherited_group_scope_in_drive_folders(
    scope: &Scope,
    layout: Option<ExportLayout>,
) -> Result<(), CliError> {
    if !scope.has_groups() || layout != Some(ExportLayout::DriveFolders) {
        return Ok(());
    }
    Err(CliError {
        code: 2,
        message: format!(
            "the drive-folders layout cannot change one group without its campaign, and the base run was limited to {}: a run made from it inherits that scope. Use --layout bulk, or make a base run without the group scope",
            scope.describe()
        ),
    })
}

/// Each `--outside-budget CAMPAIGN=AMOUNT`, split at the last `=` so a name may hold one. The
/// amount is a money value like the other budget flags.
fn outside_budgets(specs: &[String]) -> Result<Vec<OutsideBudget>, CliError> {
    specs
        .iter()
        .map(|spec| {
            let fail = |why: &str| CliError {
                code: 2,
                message: format!("--outside-budget {spec}: {why}"),
            };
            let (name, amount) = spec
                .rsplit_once('=')
                .ok_or_else(|| fail("use CAMPAIGN=AMOUNT"))?;
            let name = name.trim();
            if name.is_empty() {
                return Err(fail("the campaign name is empty"));
            }
            let daily = amount
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(Cents::from_f64)
                .ok_or_else(|| fail("the amount must be greater than 0 with at most 2 decimals"))?;
            Ok(OutsideBudget {
                name: name.into(),
                daily,
            })
        })
        .collect()
}

/// The `--business` file, loaded like `mads generate` loads it. An error is a usage error.
fn read_business(file: &Path) -> Result<BusinessFile, CliError> {
    let input: Input = load_input(file).map_err(|e| CliError {
        code: 2,
        message: format!("--business {}: {e}", file.display()),
    })?;
    Ok(BusinessFile {
        path: file.display().to_string(),
        input,
    })
}

/// The `[guardrails]` table of a TOML file. A file that cannot be read or is not valid stops the
/// command before anything is written: a limit that was not read must not be skipped. A file with
/// no `[guardrails]` table stops it too; an empty table means no limits.
fn read_guardrails(file: &Path, daily: Cents) -> Result<Guardrails, CliError> {
    let fail = |message: String| CliError { code: 2, message };
    let text = std::fs::read_to_string(file)
        .map_err(|e| fail(format!("cannot read --guardrails {}: {e}", file.display())))?;
    parse_guardrails_toml(&text, daily)
        .map_err(|e| fail(format!("--guardrails {}: {e}", file.display())))
}

/// One line per thing the reports told, before the missions start.
fn summary(p: &Performance) -> String {
    let mut lines = Vec::new();
    let window = p.window.as_ref().map_or_else(
        || "no date range".to_string(),
        |w| format!("{} to {}, {} days", w.start, w.end, w.days),
    );
    lines.push(format!("reports: {} read ({window})", p.reports.len()));
    lines.extend(p.unknown_files.iter().map(|u| format!("skipped: {u}")));
    if let Some(file) = &p.business_file {
        lines.push(format!(
            "business file: {file} replaces the base run's input"
        ));
        lines.extend(p.business_changes.iter().map(|c| format!("  {c}")));
    }
    if let Some(file) = &p.app_events_file {
        lines.push(format!("app events: {file} read"));
    }
    if p.mixed_windows {
        lines.push(
            "warning: the reports cover different dates, export them for the same dates".into(),
        );
    }
    if !p.ignored_campaigns.is_empty() {
        lines.push(format!(
            "not in this run: {}",
            p.ignored_campaigns.join(", ")
        ));
    }
    let thin: Vec<&str> = p
        .campaigns
        .iter()
        .filter(|c| c.thin)
        .map(|c| c.name.as_str())
        .collect();
    if !thin.is_empty() {
        lines.push(format!(
            "too little data, structure only: {}",
            thin.join(", ")
        ));
    }
    lines.extend(p.findings());
    if !p.drift.is_empty() {
        lines.push(format!("drift since the last run ({DRIFT_SOURCE}):"));
        lines.extend(p.drift.lines().into_iter().map(|l| format!("  {l}")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use mads_core::{
        input::AppStore,
        perf::{
            AppPerf, CampaignDrift, CampaignPerf, Drift, DriftKind, LiveStatus,
            NO_ACTION_FOR_STORE, Network, NetworkPerf, OutsideCampaign, StoreEvents,
        },
    };

    use mads_core::perf::ScopedGroup;

    use super::*;

    #[test]
    fn an_outside_budget_splits_at_the_last_equals_sign() {
        let one = |spec: &str| outside_budgets(&[spec.to_string()]);
        let got = one("Campanha antiga=15.5").unwrap();
        assert_eq!(
            (got[0].name.as_str(), got[0].daily),
            ("Campanha antiga", Cents(1550))
        );
        let got = one(" A=B: c = 20 ").unwrap();
        assert_eq!(
            (got[0].name.as_str(), got[0].daily),
            ("A=B: c", Cents(2000))
        );
        assert!(outside_budgets(&[]).unwrap().is_empty());
        let two = outside_budgets(&["a=1".into(), "b=2".into()]).unwrap();
        assert_eq!(two.len(), 2);
    }

    #[test]
    fn a_bad_outside_budget_exits_2() {
        for bad in [
            "x=0", "x=-1", "x=1.234", "x=abc", "x=", "x=NaN", "=5", "semigual",
        ] {
            let err = outside_budgets(&[bad.to_string()]).unwrap_err();
            assert_eq!(err.code, 2, "{bad}");
            assert!(err.message.contains(bad), "{}", err.message);
        }
        let msg = outside_budgets(&["x=0".to_string()]).unwrap_err().message;
        assert!(
            msg.contains("greater than 0 with at most 2 decimals"),
            "{msg}"
        );
    }

    #[test]
    fn the_summary_names_the_app_events_before_the_missions_start() {
        let app = AppPerf::new(
            AppStore::GooglePlay,
            StoreEvents {
                installs: 2000.0,
                in_app_actions: 100.0,
            },
            300.0,
            2400.0,
        );
        let p = Performance {
            app_events_file: Some("events.csv".into()),
            campaigns: vec![CampaignPerf {
                name: "App Android".into(),
                app: Some(app),
                ..Default::default()
            }],
            ..Default::default()
        };
        let text = summary(&p);
        assert!(text.contains("app events: events.csv read"), "{text}");
        assert!(
            text.contains(
                "app events of App Android: 2000 installs seen by the app, 100 in-app actions (5% of the installs), 3.00 per in-app action, Google counts 1.2 conversions per install seen"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_summary_names_an_app_campaign_with_no_conversion_action_for_its_store() {
        let p = Performance {
            campaigns: vec![
                CampaignPerf {
                    name: "App iOS".into(),
                    untracked: true,
                    untracked_reason: Some(NO_ACTION_FOR_STORE.into()),
                    ..Default::default()
                },
                CampaignPerf {
                    name: "App Android".into(),
                    accidental_display_clicks: true,
                    networks: vec![NetworkPerf {
                        network: Network::Display,
                        cost_share_pct: Some(60.0),
                        conversions_share_pct: None,
                        ctr_pct: Some(22.5),
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let text = summary(&p);
        assert!(
            text.contains("untracked, no conversion action for this store"),
            "{text}"
        );
        assert!(text.contains("App iOS"), "{text}");
        assert!(
            text.contains("Display CTR of App Android is 22.5%"),
            "{text}"
        );
    }

    #[test]
    fn the_summary_names_the_business_file_and_what_changed() {
        let p = Performance {
            business_file: Some("new/business.toml".into()),
            business_changes: vec!["goal: \"a\" became \"b\"".into()],
            ..Default::default()
        };
        let text = summary(&p);
        assert!(text.contains("business file: new/business.toml"), "{text}");
        assert!(text.contains("  goal: \"a\" became \"b\""), "{text}");
        assert!(!summary(&Performance::default()).contains("business file"));
    }

    #[test]
    fn a_bad_business_file_exits_2_with_the_loader_message() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("business.toml");
        std::fs::write(&bad, "[business\n").unwrap();
        for file in [bad, dir.path().join("missing.toml")] {
            let err = read_business(&file).unwrap_err();
            assert_eq!(err.code, 2);
            assert!(err.message.contains("--business"), "{}", err.message);
            assert!(
                err.message.contains(&file.display().to_string()),
                "{}",
                err.message
            );
        }
    }

    #[test]
    fn without_app_events_the_summary_says_nothing_about_them() {
        let p = Performance {
            campaigns: vec![CampaignPerf {
                name: "App Android".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!summary(&p).contains("app events"));
    }

    #[test]
    fn the_summary_names_the_drift_and_the_spend_outside_the_run() {
        let p = Performance {
            drift: Drift {
                campaigns: vec![CampaignDrift {
                    name: "App Android".into(),
                    change: DriftKind::Budget {
                        was: 100.0,
                        now: 150.0,
                    },
                }],
                ads: Vec::new(),
                account_budget_pct: Some(140.0),
            },
            outside: vec![OutsideCampaign {
                name: "Old".into(),
                live_status: Some(LiveStatus::Enabled),
                cost_share_pct: Some(25.0),
                spends_blind: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let text = summary(&p);
        for needle in [
            "drift since the last run (changed outside mads (by hand or by auto-applied recommendations)):",
            "  App Android: daily budget is 50% higher than the last run exported",
            "add up to 140% of the daily budget of this run",
            "Old (25% of the account cost, 0 clicks)",
            "pass --pause-outside-run to pause them",
        ] {
            assert!(text.contains(needle), "missing {needle} in\n{text}");
        }
        assert!(!summary(&Performance::default()).contains("drift"));
    }

    #[test]
    fn only_group_is_refused_with_the_drive_folders_layout_and_only_campaign_is_not() {
        let groups = vec!["Discover wines".to_string()];
        let drive = Some(ExportLayout::DriveFolders);
        let err = refuse_only_group_in_drive_folders(&groups, drive).unwrap_err();
        assert_eq!(err.code, 2);
        assert!(err.message.contains("--only-group"), "{}", err.message);
        assert!(err.message.contains("drive-folders"), "{}", err.message);
        for layout in [None, Some(ExportLayout::Bulk)] {
            assert!(refuse_only_group_in_drive_folders(&groups, layout).is_ok());
        }
        assert!(refuse_only_group_in_drive_folders(&[], drive).is_ok());
    }

    #[test]
    fn an_inherited_group_scope_is_refused_with_drive_folders_and_a_campaign_scope_is_not() {
        let groups = Scope {
            campaigns: Vec::new(),
            groups: vec![ScopedGroup {
                campaign: "Shop".into(),
                group: "Discover wines".into(),
            }],
        };
        let drive = Some(ExportLayout::DriveFolders);
        let err = refuse_inherited_group_scope_in_drive_folders(&groups, drive).unwrap_err();
        assert_eq!(err.code, 2);
        assert!(err.message.contains("base run"), "{}", err.message);
        assert!(err.message.contains("drive-folders"), "{}", err.message);
        assert!(
            err.message.contains("Shop / Discover wines"),
            "{}",
            err.message
        );
        for layout in [None, Some(ExportLayout::Bulk)] {
            assert!(refuse_inherited_group_scope_in_drive_folders(&groups, layout).is_ok());
        }
        let whole = Scope {
            campaigns: vec!["Shop".into()],
            groups: Vec::new(),
        };
        assert!(refuse_inherited_group_scope_in_drive_folders(&whole, drive).is_ok());
    }
}
