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

/// "cartuxa tinto" serves as exact in Vinhos. The paused "alamos malbec preço", the keyword of the
/// paused old campaign and the one that names no product are not kept for E52.
const KEYWORDS: &str = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 30 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\nAtivado,vinellu,Correspondência ampla,Vinellu - Marca,Marca,Qualificado,\"1.200\",\"40,00\",60,\"2,00\"\nAtivado,[cartuxa tinto],Correspondência exata,Vinellu - Vinhos,Portugal,Qualificado,100,\"3,00\",5,\"1,00\"\nPausado,\"\"\"alamos malbec preço\"\"\",Correspondência de frase,Vinellu - Vinhos,Malbec,Pausado,0,\"0,00\",0,\"0,00\"\nAtivado,\"\"\"luigi bosca\"\"\",Correspondência de frase,Gaps: antigo,Luigi,Campanha pausada,0,\"0,00\",0,\"0,00\"\nAtivado,\"\"\"malbec argentino\"\"\",Correspondência de frase,Vinellu - Vinhos,Malbec,Qualificado,50,\"2,00\",4,\"0,00\"\n";

/// The searches of the period: Alamos Malbec gets 47 clicks, Cartuxa 3.
const TERMS: &str = "Relatório de termos de pesquisa\n3 de outubro de 2026 - 30 de outubro de 2026\nTermo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\nalamos malbec,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,30,600,\"15,00\",\"1,00\"\nalamos malbec preço,Correspondência ampla,Nenhum,Vinellu - Vinhos,Malbec,12,200,\"6,00\",\"1,00\"\nalamos malbec safra,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,5,200,\"2,00\",\"0,00\"\ncartuxa reserva 2019,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,3,100,\"1,00\",\"0,00\"\n";

fn files(with_campaigns: bool) -> Vec<ReportInput> {
    with_terms(with_campaigns, TERMS)
}

fn with_terms(with_campaigns: bool, terms: &str) -> Vec<ReportInput> {
    let mut out = vec![
        ("palavras.csv".to_string(), read_table(KEYWORDS.as_bytes())),
        ("termos.csv".to_string(), read_table(terms.as_bytes())),
    ];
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

[[campaign.live_negative]]
campaign = "Vinellu - Marca"
keywords = ["alamos malbec", "luigi bosca tinto"]

[[campaign.live_negative]]
campaign = "Vinellu - Vinhos"
keywords = ["Alamos Malbec Preço"]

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

[[campaign.live_negative]]
campaign = "Vinellu - Marca"
keywords = ["cartuxa barato"]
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
    assert_eq!(
        live.performance.own_campaigns,
        ["Gaps: malbec", "Gaps: portugal"]
    );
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

// ---- E52: keywords that already serve in the live account ----

fn performance_of(ws: &Workspace) -> &Performance {
    &ws.live.as_ref().unwrap().performance
}

#[test]
fn the_live_keywords_kept_are_the_serving_ones_that_name_an_approved_product() {
    let ws = build_ws(GAPS).unwrap();
    assert_eq!(
        performance_of(&ws).live_keywords,
        [
            crate::perf::LiveKeyword {
                campaign: "Vinellu - Vinhos".into(),
                text: "cartuxa tinto".into(),
                match_type: MatchType::Exact,
            },
            crate::perf::LiveKeyword {
                campaign: "Vinellu - Vinhos".into(),
                text: "malbec argentino".into(),
                match_type: MatchType::Phrase,
            },
        ],
        "paused, stopped and broad keywords are left out; 'malbec' is a word of Alamos Malbec"
    );
    let only_malbec = GAPS.replace(
        "url = \"https://vinellu.com/w/cartuxa\"\napproved = true",
        "url = \"https://vinellu.com/w/cartuxa\"\napproved = false",
    );
    let ws = build_ws(&only_malbec).unwrap();
    assert!(
        performance_of(&ws)
            .live_keywords
            .iter()
            .all(|k| k.text != "cartuxa tinto"),
        "Cartuxa is not approved: its live keywords are not stored"
    );
}

/// The live "cartuxa tinto" is exact. As a phrase seed it is another keyword; as an exact twin it
/// would repeat the live one, so the twin goes to the next seed by clicks.
#[test]
fn an_exact_twin_the_live_account_serves_is_skipped_for_the_next_seed() {
    let two = GAPS.replace(
        "keywords = [\"cartuxa tinto\"]",
        "keywords = [\"cartuxa tinto\", \"cartuxa safra\"]",
    );
    let terms = format!(
        "{TERMS}cartuxa tinto,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,9,100,\"1,00\",\"0,00\"\ncartuxa safra,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,4,100,\"1,00\",\"0,00\"\n"
    );
    let ws = alongside_workspace(
        testutil::input(),
        &with_terms(true, &terms),
        &gaps(&two),
        &opts(3001),
    )
    .unwrap();
    let p = performance_of(&ws);
    assert_eq!(p.exact_seeds["cartuxa"], ["cartuxa safra"]);
    assert_eq!(
        p.seeds["cartuxa"],
        ["cartuxa tinto", "cartuxa safra"],
        "the phrase seed stays"
    );
}

/// The live "malbec argentino" is phrase: as a phrase seed it is refused before the run.
#[test]
fn a_phrase_seed_the_live_account_serves_is_refused_e52() {
    let bad = GAPS.replace(
        "\"alamos malbec preço\", \"alamos malbec\"",
        "\"alamos malbec preço\", \"malbec argentino\"",
    );
    let e = err(&bad);
    assert!(
        e.starts_with("E52: phrase seed 'malbec argentino' of 'alamos-malbec'")
            && e.contains("phrase keyword of the live campaign 'Vinellu - Vinhos'")
            && e.contains("gaps.toml"),
        "{e}"
    );
}

/// The Cartuxa group of the alongside run, written by an agent with the given keywords.
fn cartuxa_args(extra: Value) -> Value {
    json!({
        "name": "Cartuxa", "default_cpc": 1.5, "cpc_rationale": "estimativa conservadora",
        "keywords": {"variants": ["cartuxa"], "modifiers": ["review"], "exact_heads": true, "extra": extra},
        "negatives": [],
        "rsa": {"headlines": ["cartuxa", "cartuxa review", "cartuxa safra", "Vale a pena provar", "Compare antes de abrir"],
                "descriptions": ["Descricao do grupo para teste"], "path1": "vinhos", "path2": ""}
    })
}

#[tokio::test]
async fn upsert_ad_group_refuses_a_live_keyword_with_its_match_type_e52() {
    let ws = with_kit(build_ws(GAPS).unwrap()).await;
    let slug = MissionKind::Campaign {
        slug: "gaps-portugal".into(),
    };
    let t = tools_for(&ws, slug).await;
    let before = ws.lock().await.account.clone();
    let out = t
        .call(
            "upsert_ad_group",
            cartuxa_args(json!([{"text": "Cartuxa  Tinto", "match": "exact"}])),
        )
        .await;
    let errors = out.content["errors"].as_array().unwrap();
    let codes: Vec<&str> = errors.iter().map(|e| e["code"].as_str().unwrap()).collect();
    assert_eq!(codes, ["E52"], "{}", out.content);
    assert!(
        errors[0]["message"]
            .as_str()
            .unwrap()
            .contains("'Vinellu - Vinhos'"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t
        .call(
            "upsert_ad_group",
            cartuxa_args(json!([{"text": "cartuxa tinto", "match": "phrase"}])),
        )
        .await;
    assert!(
        !out.is_error,
        "the other match type is allowed: {}",
        out.content
    );
}

#[test]
fn the_finalize_backstop_names_a_live_keyword_e52() {
    let mut ws = build_ws(GAPS).unwrap();
    let live = ws.live.take().unwrap();
    let mut campaigns = ws.account.campaigns.clone();
    campaigns[1].ad_groups.push(crate::google::AdGroup {
        name: "Cartuxa".into(),
        main_keyword: "cartuxa".into(),
        default_cpc: Cents(150),
        cpc_rationale: String::new(),
        final_url: "https://vinellu.com/w/cartuxa".into(),
        keywords: vec![Keyword {
            text: "cartuxa tinto".into(),
            match_type: MatchType::Exact,
        }],
        negatives: Vec::new(),
        rsa: Default::default(),
    });
    let codes: Vec<String> = live
        .live_keyword_issues(&campaigns)
        .into_iter()
        .map(|i| format!("{} {}", i.code, i.path))
        .collect();
    assert_eq!(codes, ["E52 campaigns[1].ad_groups[0].keywords[0]"]);
}

// ---- exact twins: the seeds with the most clicks are exact keywords too ----

#[test]
fn the_seeds_with_most_clicks_get_exact_twins() {
    let ws = build_ws(GAPS).unwrap();
    let p = performance_of(&ws);
    assert_eq!(
        p.exact_seeds["alamos-malbec"],
        ["alamos malbec", "alamos malbec preço"],
        "most clicks first"
    );
    assert!(
        !p.exact_seeds.contains_key("cartuxa"),
        "'cartuxa tinto' had no click in the search terms report"
    );
    let theme = &ws.account.campaigns[0].planned_ad_groups[0].theme;
    assert!(
        theme.contains("exact") && theme.contains("alamos malbec"),
        "{theme}"
    );
}

#[test]
fn at_most_exact_twins_per_product_by_clicks() {
    let seeds: Vec<String> = (1..=7)
        .map(|i| format!("alamos malbec safra {i}"))
        .collect();
    let terms: String = (1..=7)
        .map(|i| {
            format!("alamos malbec safra {i},Correspondência ampla,Nenhum,Vinellu - Marca,Marca,{},100,\"1,00\",\"0,00\"\n", i * 10)
        })
        .collect();
    let list: Vec<String> = seeds.iter().map(|s| format!("\"{s}\"")).collect();
    let text = GAPS.replace(
        "[\"alamos malbec preço\", \"alamos malbec\"]",
        &format!("[{}]", list.join(", ")),
    );
    let ws = alongside_workspace(
        testutil::input(),
        &with_terms(true, &format!("{TERMS}{terms}")),
        &gaps(&text),
        &opts(3001),
    )
    .unwrap();
    assert_eq!(EXACT_TWINS, 5);
    assert_eq!(
        performance_of(&ws).exact_seeds["alamos-malbec"],
        [
            "alamos malbec safra 7",
            "alamos malbec safra 6",
            "alamos malbec safra 5",
            "alamos malbec safra 4",
            "alamos malbec safra 3"
        ]
    );
}

async fn alamos_keywords(ws: &crate::tools::SharedWorkspace, m: MatchType) -> Vec<String> {
    let guard = ws.lock().await;
    guard.account.campaigns[0].ad_groups[0]
        .keywords
        .iter()
        .filter(|k| k.match_type == m)
        .map(|k| k.text.clone())
        .collect()
}

#[tokio::test]
async fn the_exact_twins_survive_every_upsert_and_workspace_json() {
    let ws = build_ws(GAPS).unwrap();
    let back: Workspace = serde_json::from_slice(&serde_json::to_vec(&ws).unwrap()).unwrap();
    let ws = with_kit(back).await;
    let t = tools_for(
        &ws,
        MissionKind::Campaign {
            slug: "gaps-malbec".into(),
        },
    )
    .await;
    for modifier in ["review", "safra"] {
        let out = t.call("upsert_ad_group", alamos_args(modifier)).await;
        assert!(!out.is_error, "{}", out.content);
        let exact = alamos_keywords(&ws, MatchType::Exact).await;
        assert!(
            exact.contains(&"alamos malbec preço".to_string()),
            "{modifier}: {exact:?}"
        );
        assert_eq!(
            exact.iter().filter(|k| *k == "alamos malbec").count(),
            1,
            "an exact twin the agent wrote is not doubled: {exact:?}"
        );
    }
}

// ---- the baseline of the products' searches, and the negatives for the live campaigns ----

#[test]
fn the_baseline_sums_the_searches_of_each_product_in_every_campaign() {
    let ws = build_ws(GAPS).unwrap();
    let before = performance_of(&ws).demand_before.clone().unwrap();
    assert_eq!(before.window.as_ref().unwrap().days, 28);
    let ids: Vec<&str> = before.products.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["alamos-malbec", "luigi-bosca", "cartuxa"]);
    let alamos = before.product("alamos-malbec").unwrap();
    assert_eq!(alamos.name, "Alamos Malbec");
    assert_eq!((alamos.all.clicks, alamos.all.impressions), (47, 1000));
    assert_eq!(alamos.all.cost, 23.0);
    assert_eq!(alamos.all.conversions, 2.0);
    assert_eq!(alamos.all.ctr_pct, Some(4.7));
    assert_eq!(alamos.run.clicks, 0, "the new campaigns do not exist yet");
    assert_eq!(before.product("cartuxa").unwrap().all.clicks, 3);
    assert_eq!(before.product("luigi-bosca").unwrap().all.clicks, 0);
    let none = alongside_workspace(
        testutil::input(),
        &[
            ("palavras.csv".to_string(), read_table(KEYWORDS.as_bytes())),
            (
                "campanhas.csv".to_string(),
                read_table(CAMPAIGNS.as_bytes()),
            ),
        ],
        &gaps(GAPS),
        &opts(3001),
    )
    .unwrap();
    assert!(
        performance_of(&none).demand_before.is_none(),
        "no search terms report, no baseline"
    );
}

#[test]
fn the_live_negatives_are_the_seeds_of_approved_products_only() {
    let ws = build_ws(GAPS).unwrap();
    let got: Vec<(String, Vec<String>)> = performance_of(&ws)
        .live_negatives
        .iter()
        .map(|n| (n.campaign.clone(), n.keywords.clone()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "Vinellu - Marca".to_string(),
                vec!["alamos malbec".to_string()]
            ),
            (
                "Vinellu - Vinhos".to_string(),
                vec!["Alamos Malbec Preço".to_string()]
            ),
        ],
        "not a seed, or a block that approves nothing: left out"
    );
}

#[test]
fn without_a_keywords_report_e52_is_unchecked_and_says_so() {
    let ws = build_ws(GAPS).unwrap();
    assert_eq!(unchecked_warning(performance_of(&ws)), None);
    let files = vec![
        ("termos.csv".to_string(), read_table(TERMS.as_bytes())),
        (
            "campanhas.csv".to_string(),
            read_table(CAMPAIGNS.as_bytes()),
        ),
    ];
    let ws = alongside_workspace(testutil::input(), &files, &gaps(GAPS), &opts(3001)).unwrap();
    let p = performance_of(&ws);
    assert!(p.live_keywords.is_empty());
    let w = unchecked_warning(p).unwrap();
    assert!(w.contains("no keywords report") && w.contains("E52"), "{w}");
    let mut off = p.clone();
    off.alongside = false;
    assert_eq!(unchecked_warning(&off), None, "only in the mode");
}

/// A live phrase "malbec" names no whole product (nor alias) but shares a word with Alamos Malbec:
/// an agent's phrase "malbec" in the Alamos group would bid against it.
#[tokio::test]
async fn a_live_keyword_that_shares_a_word_with_a_product_is_checked_e52() {
    let keywords = format!(
        "{KEYWORDS}Ativado,\"\"\"malbec\"\"\",Correspondência de frase,Vinellu - Vinhos,Malbec,Qualificado,40,\"2,00\",3,\"0,00\"\nAtivado,\"\"\"vinho barato\"\"\",Correspondência de frase,Vinellu - Vinhos,Outros,Qualificado,40,\"2,00\",3,\"0,00\"\n"
    );
    let files = vec![
        ("palavras.csv".to_string(), read_table(keywords.as_bytes())),
        ("termos.csv".to_string(), read_table(TERMS.as_bytes())),
        (
            "campanhas.csv".to_string(),
            read_table(CAMPAIGNS.as_bytes()),
        ),
    ];
    let ws = alongside_workspace(testutil::input(), &files, &gaps(GAPS), &opts(3001)).unwrap();
    let texts: Vec<&str> = performance_of(&ws)
        .live_keywords
        .iter()
        .map(|k| k.text.as_str())
        .collect();
    assert!(texts.contains(&"malbec"), "{texts:?}");
    assert!(
        !texts.contains(&"vinho barato"),
        "no word of a product: {texts:?}"
    );
    let ws = with_kit(ws).await;
    let t = tools_for(
        &ws,
        MissionKind::Campaign {
            slug: "gaps-malbec".into(),
        },
    )
    .await;
    let mut args = alamos_args("review");
    args["keywords"]["extra"] = json!([{"text": "malbec", "match": "phrase"}]);
    let out = t.call("upsert_ad_group", args).await;
    let codes: Vec<&str> = out.content["errors"]
        .as_array()
        .map(|e| e.iter().filter_map(|i| i["code"].as_str()).collect())
        .unwrap_or_default();
    assert!(codes.contains(&"E52"), "{}", out.content);
}

// ---- E52 ignores accents: Google serves "carménère" and "carmenere" as one search ----

/// The live Vinhos campaign serves `[vinho carménère]`, `"melhor carmenere"` and
/// `"safra carménère"`, with accents and without.
const CHILE_KEYWORDS: &str = "Ativado,[vinho carménère],Correspondência exata,Vinellu - Vinhos,Chile,Qualificado,80,\"2,00\",4,\"0,00\"\nAtivado,\"\"\"melhor carmenere\"\"\",Correspondência de frase,Vinellu - Vinhos,Chile,Qualificado,60,\"2,00\",3,\"0,00\"\nAtivado,\"\"\"safra carménère\"\"\",Correspondência de frase,Vinellu - Vinhos,Chile,Qualificado,60,\"2,00\",3,\"0,00\"\n";

/// The catalog with Vale Andino Carménère, a fictional Chilean wine.
fn chile_input() -> Input {
    let mut input = testutil::input();
    input.catalog.push(CatalogItem {
        image: None,
        id: "vale-andino".into(),
        name: "Vale Andino Carménère".into(),
        url: "https://vinellu.com/w/vale-andino".into(),
        category: "chile".into(),
        aliases: vec!["vale andino".into()],
        third_party: true,
        notes: String::new(),
    });
    input
}

/// GAPS plus a Chile block approving Vale Andino with `seeds` (a TOML array body).
fn chile_gaps(seeds: &str) -> String {
    format!(
        "{GAPS}\n[[campaign]]\nname = \"Gaps: chile\"\ncategory = \"chile\"\n\n[[campaign.product]]\nid = \"vale-andino\"\nname = \"Vale Andino Carménère\"\nurl = \"https://vinellu.com/w/vale-andino\"\napproved = true\npriority = \"normal\"\nkeywords = [{seeds}]\n"
    )
}

fn chile_files(live: &str, terms: &str) -> Vec<ReportInput> {
    let keywords = format!("{KEYWORDS}{live}");
    vec![
        ("palavras.csv".to_string(), read_table(keywords.as_bytes())),
        ("termos.csv".to_string(), read_table(terms.as_bytes())),
        (
            "campanhas.csv".to_string(),
            read_table(CAMPAIGNS.as_bytes()),
        ),
    ]
}

fn chile_ws(seeds: &str) -> Result<Workspace, AlongsideError> {
    alongside_workspace(
        chile_input(),
        &chile_files(CHILE_KEYWORDS, TERMS),
        &gaps(&chile_gaps(seeds)),
        &opts(4001),
    )
}

#[test]
fn a_phrase_seed_the_live_account_serves_with_other_accents_is_refused_e52() {
    for (seed, live) in [
        ("melhor carménère", "Vinellu - Vinhos"),
        ("safra carmenere", "Vinellu - Vinhos"),
    ] {
        let e = chile_ws(&format!("\"vale andino\", \"{seed}\""))
            .unwrap_err()
            .to_string();
        assert!(
            e.starts_with(&format!("E52: phrase seed '{seed}' of 'vale-andino'"))
                && e.contains(&format!("live campaign '{live}'")),
            "{e}"
        );
    }
    assert!(
        chile_ws("\"vale andino\", \"vinho carmenere\"").is_ok(),
        "the live one is exact: a phrase seed is another keyword"
    );
}

#[test]
fn an_exact_twin_the_live_account_serves_with_accents_is_skipped() {
    let terms = format!(
        "{TERMS}vinho carmenere,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,9,100,\"1,00\",\"0,00\"\nvale andino,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,4,100,\"1,00\",\"0,00\"\n"
    );
    let ws = alongside_workspace(
        chile_input(),
        &chile_files(CHILE_KEYWORDS, &terms),
        &gaps(&chile_gaps("\"vinho carmenere\", \"vale andino\"")),
        &opts(4001),
    )
    .unwrap();
    let p = performance_of(&ws);
    assert_eq!(p.exact_seeds["vale-andino"], ["vale andino"]);
    assert_eq!(p.seeds["vale-andino"], ["vinho carmenere", "vale andino"]);
}

/// The Vale Andino group of the Chile campaign, written by an agent with the given keywords.
fn vale_andino_args(extra: Value) -> Value {
    json!({
        "name": "Vale Andino Carménère", "default_cpc": 1.5, "cpc_rationale": "estimativa conservadora",
        "keywords": {"variants": ["vale andino"], "modifiers": ["review"], "exact_heads": true, "extra": extra},
        "negatives": [],
        "rsa": {"headlines": ["vale andino", "vale andino review", "vale andino safra", "Vale a pena provar", "Compare antes de abrir"],
                "descriptions": ["Descricao do grupo para teste"], "path1": "vinhos", "path2": ""}
    })
}

#[tokio::test]
async fn upsert_ad_group_refuses_a_live_keyword_with_other_accents_e52() {
    let ws = with_kit(chile_ws("\"vale andino\"").unwrap()).await;
    let t = tools_for(
        &ws,
        MissionKind::Campaign {
            slug: "gaps-chile".into(),
        },
    )
    .await;
    let before = ws.lock().await.account.clone();
    for (text, m) in [
        ("Vinho Carmenere", "exact"),
        ("melhor carménère", "phrase"),
        ("safra carmenere", "phrase"),
    ] {
        let out = t
            .call(
                "upsert_ad_group",
                vale_andino_args(json!([{"text": text, "match": m}])),
            )
            .await;
        let errors = out.content["errors"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let codes: Vec<&str> = errors.iter().filter_map(|e| e["code"].as_str()).collect();
        assert_eq!(codes, ["E52"], "{text} {m}: {}", out.content);
        let msg = errors[0]["message"].as_str().unwrap();
        assert!(
            msg.contains(&format!("'{}'", normalize(text))) && msg.contains("'Vinellu - Vinhos'"),
            "the message keeps the agent's spelling: {msg}"
        );
        assert_eq!(
            ws.lock().await.account,
            before,
            "a refused call changes nothing"
        );
    }
    let out = t
        .call(
            "upsert_ad_group",
            vale_andino_args(json!([{"text": "vinho carmenere", "match": "phrase"}])),
        )
        .await;
    assert!(
        !out.is_error,
        "the other match type is allowed: {}",
        out.content
    );
}

/// A live keyword that shares no word with the product's name or aliases but one with a seed of
/// `gaps.toml` bids on the searches the seed opens, so it is kept for E52.
#[test]
fn a_live_keyword_that_shares_a_word_only_with_a_seed_is_kept() {
    let live = "Ativado,\"\"\"tinto argentino\"\"\",Correspondência de frase,Vinellu - Vinhos,Outros,Qualificado,40,\"2,00\",3,\"0,00\"\nAtivado,\"\"\"vinho barato\"\"\",Correspondência de frase,Vinellu - Vinhos,Outros,Qualificado,40,\"2,00\",3,\"0,00\"\n";
    let ws = alongside_workspace(
        chile_input(),
        &chile_files(live, TERMS),
        &gaps(&chile_gaps("\"vale andino\", \"carmenere tinto chileno\"")),
        &opts(4001),
    )
    .unwrap();
    let texts: Vec<&str> = performance_of(&ws)
        .live_keywords
        .iter()
        .map(|k| k.text.as_str())
        .collect();
    assert!(
        texts.contains(&"tinto argentino"),
        "'tinto' is a word of a seed: {texts:?}"
    );
    assert!(
        !texts.contains(&"vinho barato"),
        "no word of a product or seed: {texts:?}"
    );
    let words = &performance_of(&ws).seed_words;
    assert!(
        words.contains("tinto") && words.contains("chileno"),
        "kept for every optimize of the run: {words:?}"
    );
}

/// The same live keyword twice, once with accents: kept once, the first spelling, in report order.
#[test]
fn the_live_keywords_are_kept_once_by_folded_text_in_report_order() {
    let live = format!(
        "{CHILE_KEYWORDS}Ativado,[vinho carmenere],Correspondência exata,Vinellu - Vinhos,Outros,Qualificado,10,\"1,00\",1,\"0,00\"\n"
    );
    let ws = alongside_workspace(
        chile_input(),
        &chile_files(&live, TERMS),
        &gaps(&chile_gaps("\"vale andino\"")),
        &opts(4001),
    )
    .unwrap();
    let got: Vec<(&str, MatchType)> = performance_of(&ws)
        .live_keywords
        .iter()
        .map(|k| (k.text.as_str(), k.match_type))
        .collect();
    assert_eq!(
        got,
        [
            ("cartuxa tinto", MatchType::Exact),
            ("malbec argentino", MatchType::Phrase),
            ("vinho carménère", MatchType::Exact),
            ("melhor carmenere", MatchType::Phrase),
            ("safra carménère", MatchType::Phrase),
        ]
    );
}

/// Malbec approves two products and Portugal one: "1 approved product", not "1 approved
/// products". The errors that count campaigns and products say one in the singular too.
#[test]
fn counts_of_one_are_in_the_singular() {
    let ws = build_ws(GAPS).unwrap();
    let rationale: Vec<&str> = ws
        .account
        .campaigns
        .iter()
        .map(|c| c.rationale.as_str())
        .collect();
    assert!(
        rationale[0].contains(": 2 approved products that"),
        "{rationale:?}"
    );
    assert!(
        rationale[1].contains(": 1 approved product that"),
        "{rationale:?}"
    );
    let portugal = GAPS
        .split("[[campaign]]")
        .find(|block| block.contains("Gaps: portugal"))
        .map(|block| format!("[[campaign]]{block}"))
        .unwrap();
    let e = alongside_workspace(testutil::input(), &files(true), &gaps(&portugal), &opts(99))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("cannot give the 1 campaign the 1.00 a campaign needs at least"),
        "{e}"
    );
    let mut o = opts(3000);
    o.max_ad_groups = 0;
    let e = alongside_workspace(testutil::input(), &files(true), &gaps(&portugal), &o)
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("approves 1 product and the run is limited to 0 ad groups"),
        "{e}"
    );
    o.max_ad_groups = 1;
    let e = alongside_workspace(testutil::input(), &files(true), &gaps(GAPS), &o)
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("approves 3 products and the run is limited to 1 ad group:"),
        "{e}"
    );
}

// ---- seeds that differ only by accents are one keyword: Google serves them as one search ----

#[test]
fn seeds_that_differ_only_by_accents_are_kept_once_with_the_first_spelling() {
    let terms = format!(
        "{TERMS}carménère,Correspondência ampla,Nenhum,Vinellu - Marca,Marca,9,100,\"1,00\",\"0,00\"\n"
    );
    let ws = alongside_workspace(
        chile_input(),
        &chile_files(CHILE_KEYWORDS, &terms),
        &gaps(&chile_gaps("\"vale andino\", \"carmenere\", \"Carménère\"")),
        &opts(4001),
    )
    .unwrap();
    let p = performance_of(&ws);
    assert_eq!(p.seeds["vale-andino"], ["vale andino", "carmenere"]);
    assert_eq!(
        p.exact_seeds["vale-andino"],
        ["carmenere"],
        "the clicks of 'carménère' are the clicks of the seed 'carmenere'"
    );
    let chile = ws.account.campaigns.iter().find(|c| c.slug == "gaps-chile");
    let theme = &chile.unwrap().planned_ad_groups[0].theme;
    assert!(
        theme.ends_with("of this group: vale andino, carmenere; the ones with the most clicks are also exact keywords: carmenere"),
        "the theme lists the seeds mads keeps: {theme}"
    );
}

#[tokio::test]
async fn a_seed_the_agent_wrote_with_other_accents_is_not_added_again() {
    let ws = with_kit(chile_ws("\"vale andino\", \"carmenere\"").unwrap()).await;
    let t = tools_for(
        &ws,
        MissionKind::Campaign {
            slug: "gaps-chile".into(),
        },
    )
    .await;
    let out = t
        .call(
            "upsert_ad_group",
            vale_andino_args(json!([{"text": "Carménère", "match": "phrase"}])),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let campaign = guard
        .account
        .campaigns
        .iter()
        .find(|c| c.slug == "gaps-chile")
        .unwrap();
    let phrases: Vec<&str> = campaign.ad_groups[0]
        .keywords
        .iter()
        .filter(|k| k.match_type == MatchType::Phrase && fold_accents(&k.text) == "carmenere")
        .map(|k| k.text.as_str())
        .collect();
    assert_eq!(phrases, ["carménère"], "the agent's spelling, once");
}
