//! `mads optimize --only-campaign` and `--only-group` through `prepare` and the real exports, on a
//! small account with generic names: a Search campaign, an App campaign and a Demand Gen one.

use std::path::{Path, PathBuf};

use super::*;
use crate::{
    google::{
        AdGroup, AssetGroup, BidStrategy, BrandKit, Campaign, CampaignKind, Cents, Intent, Keyword,
        MatchType, Rsa, export_csvs, export_editor_live, export_editor_pauses, read_editor,
    },
    input::{App, AppStore},
    testutil,
    workspace::MissionState,
};

type Rows = Vec<std::collections::BTreeMap<String, String>>;

const SEARCH: &str = "Shop - Search";
const APP: &str = "Shop - App";
const DISCOVER: &str = "Shop - Discover";

const CAMPAIGNS: &str = "Campaign report\nOct 3, 2026 - Oct 16, 2026\nCampaign status,Campaign,Budget,Cost,Clicks,Impr.\nEnabled,Shop - Search,30.00,\"100.00\",80,\"2,000\"\nPaused,Shop - App,20.00,\"50.00\",40,\"900\"\nEnabled,Shop - Discover,10.00,\"20.00\",15,\"700\"\n";
const KEYWORDS: &str = "Keyword report\nOct 3, 2026 - Oct 16, 2026\nKeyword status,Keyword,Match type,Campaign,Ad group,Status,Impr.,Clicks,Cost\nEnabled,\"\"\"malbec\"\"\",Phrase match,Shop - Search,Red wines,Eligible,500,20,\"10.00\"\nEnabled,[red wine],Exact match,Shop - Search,Red wines,Eligible,400,10,\"5.00\"\nPaused,\"\"\"riesling\"\"\",Phrase match,Shop - Search,White wines,Eligible,0,0,\"0.00\"\nEnabled,\"\"\"pinot\"\"\",Phrase match,Shop - Search,White wines,Eligible,300,9,\"4.00\"\n";
const ADS: &str = "Ads report\nOct 3, 2026 - Oct 16, 2026\nAd status,Ad ID,Final URL,Headline 1,Description 1,Campaign,Ad group,Ad type,Impr.,Clicks,Cost\nEnabled,101,https://shop.test/red,Red one,Buy red,Shop - Search,Red wines,Responsive search ad,\"600\",25,\"8.00\"\nEnabled,102,https://shop.test/red,Red two,Buy red now,Shop - Search,Red wines,Responsive search ad,\"300\",5,\"7.00\"\nEnabled,103,https://shop.test/white,White one,Buy white,Shop - Search,White wines,Responsive search ad,\"200\",6,\"3.00\"\nEnabled,104,https://shop.test/white,White two,Buy white now,Shop - Search,White wines,Responsive search ad,\"100\",3,\"1.00\"\nEnabled,105,,Install headline,Install description,Shop - App,Install,App ad for installs,\"900\",40,\"50.00\"\nEnabled,106,https://shop.test/discover,Discover image,Discover text,Shop - Discover,Discover wines,Demand Gen image ad,\"500\",10,\"12.00\"\nEnabled,107,https://shop.test/discover,Discover video,Discover clip,Shop - Discover,Discover wines,Demand Gen video ad,\"200\",5,\"8.00\"\n";
const AD_GROUPS: &str = "Ad group report\nOct 3, 2026 - Oct 16, 2026\nAd group status,Campaign,Ad group,Impr.,Clicks,Cost\nEnabled,Shop - Search,Red wines,\"1,000\",35,\"15.00\"\nEnabled,Shop - Search,White wines,\"300\",9,\"4.00\"\nPaused,Shop - App,Install,\"900\",40,\"50.00\"\nEnabled,Shop - Discover,Discover wines,\"700\",15,\"20.00\"\n";

fn keyword(text: &str, match_type: MatchType) -> Keyword {
    Keyword {
        text: text.into(),
        match_type,
    }
}

fn ad_group(name: &str, url: &str, headline: &str, words: &[&str]) -> AdGroup {
    AdGroup {
        main_keyword: words[0].into(),
        name: name.into(),
        default_cpc: Cents(100),
        cpc_rationale: "ran".into(),
        final_url: url.into(),
        keywords: words
            .iter()
            .map(|w| keyword(w, MatchType::Phrase))
            .collect(),
        negatives: Vec::new(),
        rsa: Rsa {
            headlines: vec![headline.into()],
            descriptions: vec!["Buy now".into()],
            ..Default::default()
        },
    }
}

fn asset_group(name: &str, url: &str) -> AssetGroup {
    AssetGroup {
        name: name.into(),
        final_url: url.into(),
        business_name: "Shop".into(),
        headlines: vec!["Old headline".into()],
        long_headlines: Vec::new(),
        descriptions: vec!["Old description".into()],
        search_themes: Vec::new(),
        images: Vec::new(),
    }
}

fn campaign(name: &str, kind: CampaignKind, budget: u64) -> Campaign {
    Campaign {
        app_store: (kind == CampaignKind::AppInstalls).then_some(AppStore::GooglePlay),
        kind,
        asset_groups: Vec::new(),
        name: name.into(),
        slug: crate::input::slugify(name),
        intent: Intent::Generic,
        daily_budget: Cents(budget),
        bid_strategy: if kind == CampaignKind::Search {
            BidStrategy::ManualCpc
        } else {
            BidStrategy::MaximizeConversions
        },
        rationale: "ran".into(),
        planned_ad_groups: Vec::new(),
        ad_groups: Vec::new(),
        negatives: Vec::new(),
        assets: None,
    }
}

/// The account of the base run: what the live account has too.
fn account() -> Account {
    let mut search = campaign(SEARCH, CampaignKind::Search, 3000);
    search.ad_groups = vec![
        ad_group(
            "Red wines",
            "https://shop.test/red",
            "Red one",
            &["malbec", "red wine"],
        ),
        ad_group(
            "White wines",
            "https://shop.test/white",
            "White one",
            &["riesling", "pinot"],
        ),
    ];
    search.negatives = vec![keyword("free", MatchType::Phrase)];
    let mut app = campaign(APP, CampaignKind::AppInstalls, 2000);
    app.asset_groups = vec![asset_group("Install", "")];
    let mut discover = campaign(DISCOVER, CampaignKind::DemandGen, 1000);
    discover.asset_groups = vec![asset_group("Discover wines", "https://shop.test/discover")];
    Account {
        brand_kit: Some(BrandKit {
            headlines: vec![
                "Shop wines".into(),
                "Free delivery".into(),
                "Since 2001".into(),
            ],
            descriptions: vec!["Wines for every table".into(), "Order today".into()],
            differentiators: Vec::new(),
        }),
        campaigns: vec![search, app, discover],
    }
}

fn save_base(base: &Path, mut ws: Workspace) {
    let run = RunDir::open(base).unwrap();
    std::fs::write(run.root().join("input/business.toml"), "x").unwrap();
    ws.missions.insert("plan".into(), finished());
    ws.save(&run.workspace_path()).unwrap();
}

fn finished() -> MissionState {
    MissionState {
        status: MissionStatus::Finished,
        ..Default::default()
    }
}

/// A finished base run with the account above and the guardrail that holds back a rewrite with no
/// finding.
fn base_run(root: &Path, account: Account) -> PathBuf {
    let base = root.join("out").join("base");
    std::fs::create_dir_all(&base).unwrap();
    let mut input = testutil::input();
    input.budget.daily = Cents(6000);
    input.apps = vec![App::installs(AppStore::GooglePlay, "com.example.app")];
    input.guardrails.rewrite_only_on_findings = true;
    let mut ws = Workspace::new(input);
    ws.account = account;
    save_base(&base, ws);
    base
}

fn reports(root: &Path) -> PathBuf {
    let dir = root.join("perf");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [
        ("campaigns.csv", CAMPAIGNS),
        ("keywords.csv", KEYWORDS),
        ("ads.csv", ADS),
        ("groups.csv", AD_GROUPS),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

fn overrides(campaigns: &[&str], groups: &[&str]) -> Overrides {
    Overrides {
        only_campaigns: campaigns.iter().map(|c| (*c).to_string()).collect(),
        only_groups: groups.iter().map(|g| (*g).to_string()).collect(),
        ..Overrides::default()
    }
}

fn scope_error(root: &Path, base: &Path, o: &Overrides) -> String {
    let out = root.join("scoped");
    let Err(err) = prepare(base, &reports(root), &out, o) else {
        panic!("the scope should be refused")
    };
    assert!(matches!(err, OptimizeError::Scope(_)), "{err}");
    assert!(!out.exists(), "nothing is written when the scope fails");
    err.to_string()
}

#[test]
fn an_unknown_campaign_or_group_stops_before_anything_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let base = base_run(tmp.path(), account());
    let m = scope_error(tmp.path(), &base, &overrides(&["Shop - Nowhere"], &[]));
    assert!(m.contains("--only-campaign 'Shop - Nowhere'"), "{m}");
    let m = scope_error(tmp.path(), &base, &overrides(&[], &["Nowhere"]));
    assert!(m.contains("--only-group 'Nowhere'"), "{m}");
}

#[test]
fn an_ambiguous_group_name_lists_the_campaign_and_group_forms() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = account();
    a.campaigns[2].ad_groups = vec![ad_group("Red wines", "https://shop.test/x", "X", &["x"])];
    let base = base_run(tmp.path(), a);
    let m = scope_error(tmp.path(), &base, &overrides(&[], &["Red wines"]));
    assert!(m.contains("ambiguous"), "{m}");
    assert!(m.contains("'Shop - Search / Red wines'"), "{m}");
    assert!(m.contains("'Shop - Discover / Red wines'"), "{m}");
    let p = prepare(
        &base,
        &reports(tmp.path()),
        &tmp.path().join("ok"),
        &overrides(&[], &["Shop - Discover / Red wines"]),
    )
    .unwrap();
    assert_eq!(p.performance.scope.groups.len(), 1);
}

#[test]
fn a_campaign_name_with_the_separator_resolves() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = account();
    a.campaigns[0].name = "Shop / Search".into();
    let base = base_run(tmp.path(), a);
    let p = prepare(
        &base,
        &reports(tmp.path()),
        &tmp.path().join("ok"),
        &overrides(&[], &["Shop / Search / White wines"]),
    )
    .unwrap();
    let g = &p.performance.scope.groups[0];
    assert_eq!(
        (g.campaign.as_str(), g.group.as_str()),
        ("Shop / Search", "White wines")
    );
}

fn load(p: &Prepared) -> Workspace {
    Workspace::load(&p.run_dir.join("workspace.json")).unwrap()
}

#[test]
fn the_scope_is_saved_in_the_run_and_forces_no_new_campaigns() {
    let tmp = tempfile::tempdir().unwrap();
    let base = base_run(tmp.path(), account());
    let p = prepare(
        &base,
        &reports(tmp.path()),
        &tmp.path().join("ok"),
        &overrides(&[SEARCH], &["Discover wines"]),
    )
    .unwrap();
    let raw = std::fs::read_to_string(p.run_dir.join("workspace.json")).unwrap();
    assert!(raw.contains("\"scope\""), "{raw}");
    let live = load(&p).live.unwrap();
    assert_eq!(live.performance.scope.campaigns, [SEARCH]);
    assert_eq!(live.performance.scope.groups[0].campaign, DISCOVER);
    assert!(live.performance.no_new_campaigns);
    // The base run holds a campaign outside the scope: it is outside the run now.
    let names: Vec<_> = live
        .baseline
        .campaigns
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, [SEARCH, DISCOVER]);
    assert_eq!(live.performance.ignored_campaigns, [APP]);
    // Without a scope nothing of it is written, and an old file loads.
    let none = prepare(
        &base,
        &reports(tmp.path()),
        &tmp.path().join("none"),
        &Overrides::default(),
    )
    .unwrap();
    let raw = std::fs::read_to_string(none.run_dir.join("workspace.json")).unwrap();
    assert!(!raw.contains("\"scope\""), "{raw}");
    assert!(load(&none).live.unwrap().performance.scope.is_empty());
}

/// A finished run made with `only`, ready to be the base of another.
fn scoped_base(root: &Path, only: &Overrides) -> Prepared {
    let base = base_run(root, account());
    let first = prepare(&base, &reports(root), &root.join("one"), only).unwrap();
    let mut ws = load(&first);
    ws.missions.insert("plan".into(), finished());
    ws.save(&first.run_dir.join("workspace.json")).unwrap();
    std::fs::create_dir_all(first.run_dir.join("input")).unwrap();
    first
}

#[test]
fn a_run_made_from_a_scoped_run_keeps_the_scope_and_a_new_scope_can_narrow_it() {
    let tmp = tempfile::tempdir().unwrap();
    let first = scoped_base(tmp.path(), &overrides(&[SEARCH], &[]));
    let second = prepare(
        &first.run_dir,
        &reports(tmp.path()),
        &tmp.path().join("two"),
        &Overrides::default(),
    )
    .unwrap();
    let live = load(&second).live.unwrap();
    assert_eq!(live.performance.scope.campaigns, [SEARCH], "inherited");
    assert_eq!(live.baseline.campaigns.len(), 1);
    let again = prepare(
        &first.run_dir,
        &reports(tmp.path()),
        &tmp.path().join("three"),
        &overrides(&[], &["Red wines"]),
    )
    .unwrap();
    let scope = load(&again).live.unwrap().performance.scope;
    assert!(
        scope.campaigns.is_empty() && scope.groups.len() == 1,
        "{scope:?}"
    );
    assert!(
        scope.group_in(SEARCH, "Red wines") && !scope.group_in(SEARCH, "White wines"),
        "{scope:?}"
    );
}

#[test]
fn a_new_scope_cannot_widen_the_scope_of_the_base_run() {
    let tmp = tempfile::tempdir().unwrap();
    let first = scoped_base(tmp.path(), &overrides(&[], &["Red wines"]));
    // The base run left White wines out: a wider scope would see it as a group the plan dropped.
    let m = scope_error(tmp.path(), &first.run_dir, &overrides(&[SEARCH], &[]));
    assert!(m.contains("--only-campaign 'Shop - Search'"), "{m}");
    assert!(m.contains("can only narrow"), "{m}");
    assert!(m.contains("leaves out 'Shop - Search'"), "{m}");
    assert!(m.contains("groups Shop - Search / Red wines"), "{m}");
    let m = scope_error(
        tmp.path(),
        &first.run_dir,
        &overrides(&[], &["Shop - Search / White wines"]),
    );
    assert!(m.contains("no ad group or asset group"), "{m}");
    // The same scope, spelled again, is not wider.
    let ok = prepare(
        &first.run_dir,
        &reports(tmp.path()),
        &tmp.path().join("same"),
        &overrides(&[], &["Red wines"]),
    )
    .unwrap();
    assert_eq!(ok.performance.scope.groups.len(), 1);
}

// ---- the files ----

/// The run `prepare` makes, with the Demand Gen group rewritten as a plan would.
fn export(o: &Overrides) -> (Rows, Vec<String>) {
    export_with(account(), o)
}

fn export_with(account: Account, o: &Overrides) -> (Rows, Vec<String>) {
    let tmp = tempfile::tempdir().unwrap();
    let base = base_run(tmp.path(), account);
    let p = prepare(&base, &reports(tmp.path()), &tmp.path().join("run"), o).unwrap();
    let mut ws = load(&p);
    for c in ws.account.campaigns.iter_mut() {
        for g in c
            .asset_groups
            .iter_mut()
            .filter(|g| g.name == "Discover wines")
        {
            g.headlines = vec!["New headline".into()];
            g.descriptions = vec!["New description".into()];
        }
    }
    let live = ws.live.as_ref();
    // Both Editor files: the pause of a replaced Demand Gen ad is in the second one.
    let rows: Rows = [
        export_editor_live(&ws.input, &ws.account, live),
        export_editor_pauses(&ws.input, &ws.account, live),
    ]
    .into_iter()
    .flatten()
    .flat_map(|f| read_editor(&f.bytes).unwrap())
    .collect();
    let bulk = export_csvs(&ws.input, &ws.account, live)
        .unwrap()
        .into_iter()
        .map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
        .collect();
    (rows, bulk)
}

fn cell(r: &std::collections::BTreeMap<String, String>, k: &str) -> String {
    r.get(k).cloned().unwrap_or_default()
}

fn named(rows: &Rows, campaign: &str) -> usize {
    rows.iter()
        .filter(|r| cell(r, "Campaign") == campaign)
        .count()
}

#[test]
fn only_group_writes_rows_for_that_group_and_nothing_else() {
    let (rows, bulk) = export(&overrides(&[], &["Discover wines"]));
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|r| cell(r, "Campaign") == DISCOVER),
        "{rows:?}"
    );
    assert_eq!(named(&rows, SEARCH) + named(&rows, APP), 0);
    assert!(
        rows.iter().all(|r| !r.contains_key("Keyword")),
        "no keyword or negative row"
    );
    assert!(
        rows.iter().all(|r| !r.contains_key("Campaign Status")),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|r| !r.contains_key("Campaign Type")),
        "no campaign row"
    );
    assert!(rows.iter().all(|r| !r.contains_key("Budget")), "{rows:?}");
    assert!(
        rows.iter().all(|r| r.contains_key("Ad Group")),
        "no row of the campaign itself"
    );
    let paused: Vec<String> = rows
        .iter()
        .filter(|r| cell(r, "Status") == "Paused")
        .map(|r| cell(r, "Ad type"))
        .collect();
    assert_eq!(paused, vec!["Demand Gen image ad".to_string()], "{rows:?}");
    assert!(
        rows.iter()
            .any(|r| cell(r, "Status") == "Enabled" && cell(r, "Headline 1") == "New headline")
    );
    for file in &bulk {
        for name in [SEARCH, APP] {
            assert!(!file.contains(name), "{name} in a bulk file:\n{file}");
        }
    }
}

#[test]
fn without_a_scope_the_same_account_writes_rows_for_the_other_campaigns() {
    let (rows, _) = export(&Overrides::default());
    assert!(
        named(&rows, SEARCH) > 0 && named(&rows, APP) > 0,
        "{rows:?}"
    );
    assert!(rows.iter().any(|r| cell(r, "Keyword") == "malbec"));
    assert!(
        rows.iter()
            .any(|r| cell(r, "Status") == "Paused" && cell(r, "Keyword") == "riesling")
    );
    assert!(rows.iter().any(|r| r.contains_key("Campaign Status")));
    assert!(rows.iter().any(|r| r.contains_key("Campaign Type")));
}

#[test]
fn only_campaign_writes_the_whole_campaign_and_nothing_of_the_others() {
    let (rows, bulk) = export(&overrides(&[SEARCH], &[]));
    assert!(
        rows.iter().all(|r| cell(r, "Campaign") == SEARCH),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|r| cell(r, "Campaign Type") == "Search"),
        "the campaign row"
    );
    assert!(rows.iter().any(|r| cell(r, "Keyword") == "malbec"));
    assert!(
        rows.iter()
            .any(|r| cell(r, "Keyword") == "free" && !r.contains_key("Ad Group"))
    );
    assert_eq!(named(&rows, APP) + named(&rows, DISCOVER), 0);
    let campaigns = &bulk[0];
    assert!(campaigns.contains(SEARCH), "{campaigns}");
    for file in &bulk {
        assert!(!file.contains(APP) && !file.contains(DISCOVER), "{file}");
    }
}

#[test]
fn only_group_on_a_search_group_writes_its_keywords_but_no_campaign_row_in_any_file() {
    let (rows, bulk) = export(&overrides(&[], &["Red wines"]));
    assert!(
        rows.iter().all(|r| cell(r, "Campaign") == SEARCH),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|r| !r.contains_key("Campaign Status")),
        "{rows:?}"
    );
    assert!(rows.iter().all(|r| !r.contains_key("Campaign Type")));
    assert!(rows.iter().any(|r| cell(r, "Keyword") == "malbec"));
    assert!(
        rows.iter()
            .all(|r| cell(r, "Keyword") != "riesling" && cell(r, "Keyword") != "free")
    );
    assert!(
        rows.iter().all(|r| cell(r, "Ad Group") != "White wines"),
        "{rows:?}"
    );
    assert_eq!(
        bulk[0].lines().count(),
        1,
        "the campaign file has its header only:\n{}",
        bulk[0]
    );
    assert!(bulk[1].contains("Red wines") && !bulk[1].contains("White wines"));
    assert!(
        !bulk[3].contains("free"),
        "no campaign negative expanded:\n{}",
        bulk[3]
    );
}

#[test]
fn only_group_on_an_app_campaign_writes_its_asset_group_and_no_campaign_row() {
    let (rows, bulk) = export(&overrides(&[], &["Install"]));
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| cell(r, "Campaign") == APP), "{rows:?}");
    assert_eq!(named(&rows, SEARCH) + named(&rows, DISCOVER), 0);
    assert!(
        rows.iter().all(|r| r.contains_key("Ad Group")),
        "no row of the campaign itself: {rows:?}"
    );
    for column in ["Campaign Status", "Campaign Type", "Budget"] {
        assert!(rows.iter().all(|r| !r.contains_key(column)), "{column}");
    }
    for file in &bulk {
        for name in [SEARCH, DISCOVER] {
            assert!(!file.contains(name), "{name} in a bulk file:\n{file}");
        }
    }
}

const PMAX: &str = "Shop - PMax";

/// The account above plus a Performance Max campaign with two asset groups.
fn pmax_account() -> Account {
    let mut a = account();
    let mut pmax = campaign(PMAX, CampaignKind::PerformanceMax, 1500);
    pmax.asset_groups = vec![
        asset_group("Wines A", "https://shop.test/a"),
        asset_group("Wines B", "https://shop.test/b"),
    ];
    a.campaigns.push(pmax);
    a
}

#[test]
fn only_group_on_a_performance_max_group_leaves_its_sibling_and_the_campaign_alone() {
    let (rows, bulk) = export_with(pmax_account(), &overrides(&[], &["Shop - PMax / Wines A"]));
    assert!(
        rows.iter().any(|r| cell(r, "Asset Group") == "Wines A"),
        "{rows:?}"
    );
    for r in &rows {
        assert_eq!(cell(r, "Campaign"), PMAX, "{rows:?}");
        assert_ne!(cell(r, "Asset Group"), "Wines B", "{r:?}");
        assert_ne!(cell(r, "Ad Group"), "Wines B", "{r:?}");
    }
    for other in [SEARCH, APP, DISCOVER] {
        assert_eq!(named(&rows, other), 0, "{other}");
    }
    for column in ["Campaign Status", "Campaign Type", "Budget"] {
        assert!(rows.iter().all(|r| !r.contains_key(column)), "{column}");
    }
    assert!(
        rows.iter().all(|r| cell(r, "Status") != "Paused"),
        "the sibling group is not paused: {rows:?}"
    );
    for file in &bulk {
        assert!(!file.contains("Wines B"), "{file}");
    }
}
