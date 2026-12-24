//! The Vinellu fixtures: a live account with a brand campaign, a catalog campaign and an old
//! paused one, and a gaps.toml that approves products of two categories.

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::*;
use crate::{
    gaps::read_toml,
    google::{Issue, MatchType},
    perf::read_table,
    testutil,
    tools::{MissionKind, MissionTools, ToolHost, ToolSettings},
};

const CAMPAIGNS: &str = "Relatório de campanha\n3 de outubro de 2026 - 30 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - Marca,\"20,00\",Qualificado,,\"40,00\",\"2,00\",\"1.200\",60\nAtivada,Vinellu - Vinhos,\"30,00\",Qualificado,,\"9,00\",\"2,00\",300,25\nPausada,Gaps: antigo,\"10,00\",Pausado,,\"0,00\",\"0,00\",0,0\n";

const KEYWORDS: &str = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 30 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\nAtivado,vinellu,Correspondência ampla,Vinellu - Marca,Marca,Qualificado,\"1.200\",\"40,00\",60,\"2,00\"\n";

fn files(with_campaigns: bool) -> Vec<ReportInput> {
    let mut out = vec![("palavras.csv".to_string(), read_table(KEYWORDS.as_bytes()))];
    if with_campaigns {
        out.push((
            "campanhas.csv".to_string(),
            read_table(CAMPAIGNS.as_bytes()),
        ));
    }
    out
}

/// Malbec approves two products, Portugal one, and a third block approves nothing.
const GAPS: &str = r#"
[[campaign]]
name = "Gaps: malbec"
category = "malbec"

[[campaign.product]]
id = "alamos-malbec"
name = "Alamos Malbec"
url = "https://vinellu.com/w/alamos"
approved = true
priority = "high"
keywords = ["alamos malbec preço", "alamos malbec"]

[[campaign.product]]
id = "luigi-bosca"
name = "Luigi Bosca"
url = "https://vinellu.com/w/luigi"
approved = true
priority = "normal"
keywords = []

[[campaign]]
name = "Gaps: portugal"
category = "portugal"

[[campaign.product]]
id = "cartuxa"
name = "Cartuxa"
url = "https://vinellu.com/w/cartuxa"
approved = true
priority = "normal"
keywords = ["cartuxa tinto"]

[[campaign]]
name = "Gaps: nada"
category = "nada"

[[campaign.product]]
id = "cartuxa"
name = "Cartuxa"
url = "https://vinellu.com/w/cartuxa"
approved = false
priority = "normal"
keywords = []
"#;

fn gaps(text: &str) -> Vec<SuggestedCampaign> {
    read_toml(text).unwrap()
}

fn opts(daily: u64) -> AlongsideOptions {
    AlongsideOptions {
        daily_budget: Cents(daily),
        status: ExportStatus::Paused,
        max_ad_groups: 50,
    }
}

fn build_ws(text: &str) -> Result<Workspace, AlongsideError> {
    alongside_workspace(testutil::input(), &files(true), &gaps(text), &opts(3001))
}

#[test]
fn approved_products_become_new_search_campaigns_with_one_group_each() {
    let ws = build_ws(GAPS).unwrap();
    let names: Vec<&str> = ws
        .account
        .campaigns
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["Gaps: malbec", "Gaps: portugal"],
        "a block with no approval is left out"
    );
    let malbec = &ws.account.campaigns[0];
    assert_eq!(malbec.kind, CampaignKind::Search);
    assert_eq!(
        malbec.bid_strategy,
        BidStrategy::MaximizeClicks { max_cpc: None }
    );
    let groups: Vec<(&str, &str)> = malbec
        .planned_ad_groups
        .iter()
        .map(|g| (g.name.as_str(), g.final_url.as_str()))
        .collect();
    assert_eq!(
        groups,
        [
            ("Alamos Malbec", "https://vinellu.com/w/alamos"),
            ("Luigi Bosca", "https://vinellu.com/w/luigi")
        ]
    );
    assert!(
        malbec.planned_ad_groups[0]
            .theme
            .contains("alamos malbec preço")
    );
    assert_eq!(malbec.planned_ad_groups[0].entity_ids, ["alamos-malbec"]);
    assert_eq!(
        ws.account.campaigns[1].planned_ad_groups[0].final_url,
        "https://vinellu.com/w/cartuxa"
    );
}

#[test]
fn the_budget_is_split_by_products_and_sums_to_the_flag() {
    let ws = build_ws(GAPS).unwrap();
    let budgets: Vec<u64> = ws
        .account
        .campaigns
        .iter()
        .map(|c| c.daily_budget.0)
        .collect();
    assert_eq!(
        budgets,
        [1968, 1033],
        "1.00 each, then 2 products and 1, the remainder to the first"
    );
    assert_eq!(ws.input.budget.daily, Cents(3001));
}

#[test]
fn the_run_starts_from_an_empty_base_with_every_live_campaign_outside() {
    let ws = build_ws(GAPS).unwrap();
    let live = ws.live.as_ref().unwrap();
    assert!(live.baseline.campaigns.is_empty());
    assert!(live.performance.alongside && live.performance.plan_fixed);
    let outside: Vec<&str> = live
        .performance
        .outside
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert!(
        outside.contains(&"Vinellu - Marca") && outside.contains(&"Vinellu - Vinhos"),
        "{outside:?}"
    );
    assert!(live.performance.campaigns.is_empty());
    assert_eq!(ws.input.export.status, ExportStatus::Paused);
    assert!(ws.missions.is_empty(), "the brand kit mission still runs");
}

#[test]
fn search_only_and_the_status_flag_is_kept() {
    let mut input = testutil::input();
    input.formats = vec![CampaignKind::DemandGen];
    let mut o = opts(3000);
    o.status = ExportStatus::Enabled;
    let ws = alongside_workspace(input, &files(true), &gaps(GAPS), &o).unwrap();
    assert!(ws.input.formats.is_empty() && ws.input.apps.is_empty());
    assert_eq!(ws.input.export.status, ExportStatus::Enabled);
}

fn err(text: &str) -> String {
    build_ws(text).unwrap_err().to_string()
}

#[test]
fn a_name_the_account_has_is_refused_before_any_mission_e51() {
    let taken = GAPS.replace("Gaps: portugal", "gaps: ANTIGO");
    assert!(
        err(&taken).starts_with("E51: 'gaps: ANTIGO'"),
        "{}",
        err(&taken)
    );
}

#[test]
fn bad_approvals_are_refused() {
    let unknown = GAPS.replace("id = \"luigi-bosca\"", "id = \"nope\"");
    assert!(err(&unknown).contains("approves 'nope', which is not in the catalog"));
    let twice = GAPS.replace("approved = false", "approved = true");
    assert!(err(&twice).contains("approves 'cartuxa' more than once"));
    let same = GAPS.replace("Gaps: nada", "Gaps: Malbec");
    assert!(err(&same).contains("make the same campaign slug 'gaps-malbec'"));
    let none = GAPS.replace("approved = true", "approved = false");
    assert!(err(&none).contains("approves no product"));
}

#[test]
fn limits_are_checked_before_any_mission() {
    let mut o = opts(3000);
    o.max_ad_groups = 2;
    let e = alongside_workspace(testutil::input(), &files(true), &gaps(GAPS), &o).unwrap_err();
    assert!(
        e.to_string()
            .contains("approves 3 products and the run is limited to 2")
    );
    let e =
        alongside_workspace(testutil::input(), &files(true), &gaps(GAPS), &opts(1)).unwrap_err();
    assert!(matches!(e, AlongsideError::BudgetTooSmall { .. }), "{e}");
    let mut input = testutil::input();
    let base = input.catalog[0].clone();
    input.catalog = (0..6)
        .map(|i| CatalogItem {
            id: format!("w{i}"),
            ..base.clone()
        })
        .collect();
    let six: String = (0..6)
        .map(|i| {
            format!(
                "[[campaign]]\nname = \"Gaps: {i}\"\ncategory = \"c\"\n[[campaign.product]]\nid = \"w{i}\"\nname = \"x\"\nurl = \"{}\"\napproved = true\npriority = \"normal\"\nkeywords = []\n",
                base.url
            )
        })
        .collect();
    let e = alongside_workspace(input, &files(true), &gaps(&six), &opts(3000)).unwrap_err();
    assert!(matches!(e, AlongsideError::TooManyCampaigns(6)), "{e}");
}

#[test]
fn focus_and_a_missing_campaigns_report_are_refused() {
    let mut input = testutil::input();
    input.focus = Some(crate::input::Focus {
        name: "x".into(),
        urls: vec!["https://vinellu.com/app".into()],
        terms: Vec::new(),
    });
    let e = alongside_workspace(input, &files(true), &gaps(GAPS), &opts(3000)).unwrap_err();
    assert!(matches!(e, AlongsideError::Focus));
    let e = alongside_workspace(testutil::input(), &files(false), &gaps(GAPS), &opts(3000))
        .unwrap_err();
    assert!(matches!(e, AlongsideError::NoCampaignsReport));
}

#[test]
fn the_built_account_passes_its_own_e51() {
    let ws = build_ws(GAPS).unwrap();
    let live = ws.live.as_ref().unwrap();
    let issues: Vec<Issue> = live.alongside_issues(&ws.account.campaigns);
    assert!(issues.is_empty(), "{issues:?}");
}

// ---- the seeds of gaps.toml stay phrase keywords of their group ----

async fn tools_for(ws: &crate::tools::SharedWorkspace, kind: MissionKind) -> MissionTools {
    MissionTools::new(ws.clone(), kind, ToolSettings::default(), None)
        .await
        .unwrap()
}

/// The alongside workspace with a brand kit, as after its plan mission.
async fn with_kit(ws: Workspace) -> crate::tools::SharedWorkspace {
    let shared = Arc::new(Mutex::new(ws));
    let kit = json!({"headlines": ["Reviews reais de vinhos", "Notas de quem provou", "Baixe grátis", "Safras comentadas",
                     "Comunidade de enófilos", "Harmonize seu jantar", "Avalie seus rótulos", "Descubra rótulos novos",
                     "Guarde sua adega", "Vinellu no celular"],
       "descriptions": ["Leia reviews de quem provou e escolha melhor. Baixe o app.",
                        "Safras, notas e harmonizações num lugar só. Cadastre-se grátis.",
                        "Monte sua adega virtual e siga amigos. Comece agora."],
       "differentiators": ["Reviews de quem provou o vinho", "Safras comentadas pela comunidade"]});
    let out = tools_for(&shared, MissionKind::Plan)
        .await
        .call("set_brand_kit", kit)
        .await;
    assert!(!out.is_error, "{}", out.content);
    shared
}

/// An upsert of the Alamos group that writes none of the seeds but "alamos malbec".
fn alamos_args(modifier: &str) -> Value {
    json!({
        "name": "Alamos Malbec", "default_cpc": 1.5, "cpc_rationale": "estimativa conservadora",
        "keywords": {"variants": ["alamos malbec"], "modifiers": [modifier], "exact_heads": true},
        "negatives": [],
        "rsa": {"headlines": ["alamos malbec", "alamos malbec review", "alamos malbec safra", "Vale a pena provar", "Compare antes de abrir"],
                "descriptions": ["Descricao do grupo para teste"], "path1": "vinhos", "path2": ""}
    })
}

async fn alamos_phrases(ws: &crate::tools::SharedWorkspace) -> Vec<String> {
    let guard = ws.lock().await;
    let group = &guard.account.campaigns[0].ad_groups[0];
    assert_eq!(group.name, "Alamos Malbec");
    group
        .keywords
        .iter()
        .filter(|k| k.match_type == MatchType::Phrase)
        .map(|k| k.text.clone())
        .collect()
}

#[tokio::test]
async fn the_seeds_stay_phrase_keywords_whatever_the_agent_writes() {
    let ws = with_kit(build_ws(GAPS).unwrap()).await;
    let slug = MissionKind::Campaign {
        slug: "gaps-malbec".into(),
    };
    let t = tools_for(&ws, slug).await;
    let out = t.call("upsert_ad_group", alamos_args("review")).await;
    assert!(!out.is_error, "{}", out.content);
    let phrases = alamos_phrases(&ws).await;
    assert!(
        phrases.iter().any(|p| p == "alamos malbec preço"),
        "the seed the agent left out is added: {phrases:?}"
    );
    assert_eq!(
        phrases.iter().filter(|p| *p == "alamos malbec").count(),
        1,
        "a seed the agent wrote is not doubled: {phrases:?}"
    );
    // A rewrite of the group keeps them too.
    let out = t.call("upsert_ad_group", alamos_args("safra")).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        alamos_phrases(&ws)
            .await
            .contains(&"alamos malbec preço".to_string())
    );
}

#[tokio::test]
async fn the_seeds_survive_workspace_json_for_resume_and_export() {
    let ws = build_ws(GAPS).unwrap();
    let back: Workspace = serde_json::from_slice(&serde_json::to_vec(&ws).unwrap()).unwrap();
    let ws = with_kit(back).await;
    let slug = MissionKind::Campaign {
        slug: "gaps-malbec".into(),
    };
    let out = tools_for(&ws, slug)
        .await
        .call("upsert_ad_group", alamos_args("review"))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        alamos_phrases(&ws)
            .await
            .contains(&"alamos malbec preço".to_string())
    );
}

#[test]
fn a_seed_google_would_refuse_is_refused_before_any_mission() {
    let cases = [
        ("alamos malbec 50% off", "E08"),
        (
            "um dois tres quatro cinco seis sete oito nove dez onze",
            "E08",
        ),
        ("alamos melhor do mundo", "E50"),
    ];
    for (seed, code) in cases {
        let bad = GAPS.replace("\"alamos malbec preço\"", &format!("\"{seed}\""));
        let e = err(&bad);
        assert!(
            e.contains(code) && e.contains(seed) && e.contains("alamos-malbec"),
            "{seed}: {e}"
        );
    }
    let spaced = GAPS.replace(
        "\"alamos malbec preço\", \"alamos malbec\"",
        "\"Alamos  Malbec  Preço\", \"alamos malbec\", \"ALAMOS MALBEC\"",
    );
    let ws = build_ws(&spaced).unwrap();
    assert_eq!(
        ws.live.unwrap().performance.seeds["alamos-malbec"],
        ["alamos malbec preço", "alamos malbec"],
        "stored as normalize writes them, once each"
    );
}

// ---- the catalog page wins over the url in gaps.toml ----

#[test]
fn a_url_unlike_the_catalog_page_is_refused() {
    let moved = GAPS.replace(
        "url = \"https://vinellu.com/w/luigi\"",
        "url = \"https://elsewhere.example/luigi\"",
    );
    let e = err(&moved);
    assert!(
        e.contains("luigi-bosca")
            && e.contains("https://elsewhere.example/luigi")
            && e.contains("https://vinellu.com/w/luigi")
            && e.contains("catalog wins")
            && e.contains("mads gaps"),
        "{e}"
    );
    let unapproved = GAPS.replace(
        "url = \"https://vinellu.com/w/cartuxa\"\napproved = false",
        "url = \"https://elsewhere.example/cartuxa\"\napproved = false",
    );
    assert!(
        build_ws(&unapproved).is_ok(),
        "only approved products are checked"
    );
}

// ---- campaign slugs, the budget floor, the seed count in E13 ----

#[test]
fn names_that_make_the_same_or_no_slug_are_refused_before_any_mission() {
    let cases = [
        (
            GAPS.replace("Gaps: portugal", "Gaps - malbec"),
            "'Gaps: malbec' and 'Gaps - malbec' make the same campaign slug 'gaps-malbec'",
        ),
        (
            GAPS.replace("Gaps: malbec", "Tinto/Rosé")
                .replace("Gaps: portugal", "tinto rose"),
            "'Tinto/Rosé' and 'tinto rose' make the same campaign slug 'tinto-rose'",
        ),
        (
            GAPS.replace("Gaps: nada", "Gaps: Malbec"),
            "'Gaps: malbec' and 'Gaps: Malbec' make the same campaign slug 'gaps-malbec'",
        ),
        (
            GAPS.replace("Gaps: portugal", "!!!"),
            "campaign name '!!!' needs letters or digits",
        ),
    ];
    for (text, needle) in cases {
        let e = err(&text);
        assert!(e.contains(needle), "{needle}: {e}");
    }
}

#[test]
fn each_campaign_gets_its_minimum_first_then_the_rest_by_products() {
    let budgets = |daily: u64| -> Result<Vec<u64>, AlongsideError> {
        let ws = alongside_workspace(testutil::input(), &files(true), &gaps(GAPS), &opts(daily))?;
        Ok(ws
            .account
            .campaigns
            .iter()
            .map(|c| c.daily_budget.0)
            .collect())
    };
    assert_eq!(
        budgets(200).unwrap(),
        [100, 100],
        "2 products and 1, 2.00 in all"
    );
    assert_eq!(budgets(400).unwrap(), [234, 166]);
    assert_eq!(budgets(3001).unwrap(), [1968, 1033]);
    assert!(matches!(
        budgets(199),
        Err(AlongsideError::BudgetTooSmall { campaigns: 2, .. })
    ));
}

/// 20 seeds for Alamos Malbec, or none.
fn many_seeds(n: usize) -> String {
    let seeds: Vec<String> = (0..n)
        .map(|i| format!("\"alamos malbec safra {i}\""))
        .collect();
    GAPS.replace(
        "[\"alamos malbec preço\", \"alamos malbec\"]",
        &format!("[{}]", seeds.join(", ")),
    )
}

/// An upsert with 40 keywords of its own: 20 extra plus what the spec expands to.
fn crowded_args() -> Value {
    let mut a = alamos_args("review");
    let extra: Vec<Value> = (0..20)
        .map(|i| json!({"text": format!("alamos malbec garrafa {i}"), "match": "phrase"}))
        .collect();
    a["keywords"]["extra"] = json!(extra);
    a["keywords"]["modifiers"] = json!([
        "review",
        "safra",
        "nota",
        "harmonizacao",
        "uva",
        "teor",
        "rotulo",
        "origem",
        "tinto",
        "avaliacao"
    ]);
    a
}

#[tokio::test]
async fn the_keyword_limit_says_how_many_keywords_came_from_the_seeds() {
    let slug = || MissionKind::Campaign {
        slug: "gaps-malbec".into(),
    };
    let none = with_kit(build_ws(&many_seeds(0)).unwrap()).await;
    let out = tools_for(&none, slug())
        .await
        .call("upsert_ad_group", crowded_args())
        .await;
    assert!(
        !out.is_error,
        "the agent's own keywords fit: {}",
        out.content
    );
    let own = none.lock().await.account.campaigns[0].ad_groups[0]
        .keywords
        .len();
    assert!(own + 20 > 50, "{own} keywords of its own");

    let full = with_kit(build_ws(&many_seeds(20)).unwrap()).await;
    let before = full.lock().await.account.clone();
    let out = tools_for(&full, slug())
        .await
        .call("upsert_ad_group", crowded_args())
        .await;
    let errors = out.content["errors"].as_array().unwrap();
    let e13 = errors
        .iter()
        .find(|e| e["code"] == "E13")
        .unwrap_or_else(|| panic!("{}", out.content));
    let msg = e13["message"].as_str().unwrap();
    assert!(
        msg.contains("20 of them are the seeds of gaps.toml that mads adds"),
        "{msg}"
    );
    assert_eq!(
        full.lock().await.account,
        before,
        "a refused call changes nothing"
    );
}

// ---- a capped account: the text names what this mode can change ----

fn capped(cap: u64) -> Input {
    let mut input = testutil::input();
    input.guardrails.max_account_daily = Some(Cents(cap));
    input
}

#[test]
fn over_the_cap_asks_for_a_lower_daily_budget_only() {
    // 50.00 a day in the enabled live campaigns, 30.01 asked, a cap of 70.00.
    let e = alongside_workspace(capped(7000), &files(true), &gaps(GAPS), &opts(3001))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("the live campaigns spend 50 a day")
            && e.contains("guardrails.max_account_daily is 70")
            && e.contains("lower --daily-budget to 20 or less"),
        "{e}"
    );
    for flag in ["--pause-outside-run", "--outside-budget"] {
        assert!(!e.contains(flag), "{flag} is not a flag of this mode: {e}");
    }
    let e = alongside_workspace(capped(5000), &files(true), &gaps(GAPS), &opts(3001))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("leaves no room") && e.contains("raise guardrails.max_account_daily"),
        "{e}"
    );
    assert!(!e.contains("--pause-outside-run"), "{e}");
    assert!(
        alongside_workspace(capped(8001), &files(true), &gaps(GAPS), &opts(3001)).is_ok(),
        "at the cap is fine"
    );
}

#[test]
fn a_live_campaign_with_no_budget_asks_for_the_budget_column() {
    let no_budget = CAMPAIGNS.replace(
        "Ativada,Vinellu - Vinhos,\"30,00\"",
        "Ativada,Vinellu - Vinhos,",
    );
    let files = vec![
        ("palavras.csv".to_string(), read_table(KEYWORDS.as_bytes())),
        (
            "campanhas.csv".to_string(),
            read_table(no_budget.as_bytes()),
        ),
    ];
    let e = alongside_workspace(capped(10000), &files, &gaps(GAPS), &opts(3001))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("Vinellu - Vinhos")
            && e.contains("export the campaigns report with the Budget column"),
        "{e}"
    );
    for flag in ["--pause-outside-run", "--outside-budget"] {
        assert!(!e.contains(flag), "{flag} is not a flag of this mode: {e}");
    }
}

#[test]
fn a_huge_budget_splits_without_overflow() {
    let daily = u64::MAX - 7;
    let ws =
        alongside_workspace(testutil::input(), &files(true), &gaps(GAPS), &opts(daily)).unwrap();
    let sum: u128 = ws
        .account
        .campaigns
        .iter()
        .map(|c| u128::from(c.daily_budget.0))
        .sum();
    assert_eq!(sum, u128::from(daily));
}
