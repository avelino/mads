use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::*;
use crate::google::MatchType;
use crate::testutil;
use crate::workspace::Workspace;

type Case = (&'static str, Box<dyn Fn(&mut Value)>, &'static str);

fn shared() -> SharedWorkspace {
    Arc::new(Mutex::new(Workspace::new(testutil::input())))
}

async fn plan_tools(ws: &SharedWorkspace) -> MissionTools {
    MissionTools::new(ws.clone(), MissionKind::Plan, ToolSettings::default(), None)
        .await
        .unwrap()
}

async fn campaign_tools(ws: &SharedWorkspace, slug: &str) -> MissionTools {
    let kind = MissionKind::Campaign { slug: slug.into() };
    MissionTools::new(ws.clone(), kind, ToolSettings::default(), None)
        .await
        .unwrap()
}

fn error_codes(out: &ToolOutput) -> Vec<String> {
    out.content["errors"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| e["code"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn warning_codes(out: &ToolOutput) -> Vec<String> {
    out.content["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| e["code"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn texts(prefix: &str, n: usize) -> Vec<String> {
    (1..=n).map(|i| format!("{prefix} numero {i}")).collect()
}

fn brand_kit_args() -> Value {
    json!({"headlines": ["Reviews reais de vinhos", "Notas de quem provou", "Baixe grátis", "Safras comentadas",
                     "Comunidade de enófilos", "Harmonize seu jantar", "Avalie seus rótulos", "Descubra rótulos novos",
                     "Guarde sua adega", "Vinellu no celular"],
       "descriptions": ["Leia reviews de quem provou e escolha melhor. Baixe o app.",
                        "Safras, notas e harmonizações num lugar só. Cadastre-se grátis.",
                        "Monte sua adega virtual e siga amigos. Comece agora."],
       "differentiators": ["Reviews de quem provou o vinho", "Safras comentadas pela comunidade"]})
}

fn plan_args() -> Value {
    json!({"campaigns": [
        {"name": "Vinellu - Catalogo", "intent": "catalog", "daily_budget": 30.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "intencao alta",
         "ad_groups": [
            {"name": "alamos", "theme": "alamos malbec", "entity_ids": ["alamos-malbec"]},
            {"name": "luigi", "theme": "luigi bosca", "entity_ids": ["luigi-bosca"], "final_url": "https://vinellu.com/w/luigi"}
         ]},
        {"name": "Vinellu - Marca", "intent": "brand", "daily_budget": 20.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "protege marca",
         "ad_groups": [{"name": "marca", "theme": "vinellu", "entity_ids": []}]}
    ]})
}

/// Workspace with a brand kit and the two-campaign plan above.
async fn planned() -> SharedWorkspace {
    let ws = shared();
    let t = plan_tools(&ws).await;
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    assert!(!out.is_error, "{}", out.content);
    ws
}

fn ad_group_args(name: &str) -> Value {
    json!({
        "name": name, "default_cpc": 1.5, "cpc_rationale": "estimativa conservadora",
        "keywords": {"variants": ["alamos malbec", "alamos"], "modifiers": ["review", "safra"], "exact_heads": true},
        "negatives": [{"text": "emprego", "match": "phrase"}],
        "rsa": {"headlines": ["alamos malbec", "alamos malbec review", "alamos malbec safra", "Vale a pena provar", "Compare antes de abrir"], "descriptions": ["Descricao do grupo para teste"], "path1": "vinhos", "path2": ""}
    })
}

fn assets_args() -> Value {
    let sitelinks: Vec<Value> = ["app", "sobre", "blog", "ajuda"]
        .iter()
        .map(|p| json!({"text": format!("Link {p}"), "url": format!("https://vinellu.com/{p}")}))
        .collect();
    json!({
        "sitelinks": sitelinks,
        "callouts": texts("Callout", 4),
        "snippets": [{"header": "types", "values": texts("Tipo", 3)}]
    })
}

// ---- contract ----

#[tokio::test]
async fn plan_toolset_is_exactly_the_documented_tools() {
    let ws = shared();
    let names: Vec<String> = plan_tools(&ws)
        .await
        .specs()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(
        names,
        [
            "get_business",
            "query_catalog",
            "set_brand_kit",
            "set_account_plan",
            "finish"
        ]
    );
}

#[tokio::test]
async fn campaign_toolset_is_exactly_the_documented_tools() {
    let ws = planned().await;
    let names: Vec<String> = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .specs()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(
        names,
        [
            "get_brief",
            "upsert_ad_group",
            "set_campaign_negatives",
            "set_assets",
            "validate",
            "finish"
        ]
    );
}

#[tokio::test]
async fn unknown_tool_and_tools_of_other_missions_are_refused() {
    let ws = planned().await;
    let plan = plan_tools(&ws).await;
    for name in ["nope", "upsert_ad_group", "get_brief"] {
        let out = plan.call(name, json!({})).await;
        assert!(out.is_error);
        assert_eq!(error_codes(&out), ["UNKNOWN_TOOL"], "{name}");
    }
    let camp = campaign_tools(&ws, "vinellu-catalogo").await;
    assert_eq!(
        error_codes(&camp.call("set_account_plan", json!({})).await),
        ["UNKNOWN_TOOL"]
    );
}

#[tokio::test]
async fn unknown_argument_is_rejected_with_args_error_and_changes_nothing() {
    let ws = shared();
    let before = ws.lock().await.clone();
    let out = plan_tools(&ws)
        .await
        .call(
            "set_brand_kit",
            json!({"headlines": [], "descriptions": [], "oops": 1}),
        )
        .await;
    assert!(out.is_error);
    assert_eq!(error_codes(&out), ["ARGS"]);
    assert_eq!(*ws.lock().await, before);
}

#[tokio::test]
async fn call_budget_returns_limit_error() {
    let ws = shared();
    let settings = ToolSettings {
        max_turns: 1,
        ..ToolSettings::default()
    };
    let t = MissionTools::new(ws, MissionKind::Plan, settings, None)
        .await
        .unwrap();
    for _ in 0..4 {
        assert!(!t.call("get_business", json!({})).await.is_error);
    }
    assert_eq!(
        error_codes(&t.call("get_business", json!({})).await),
        ["LIMIT"]
    );
}

#[tokio::test]
async fn campaign_mission_for_unknown_slug_cannot_be_created() {
    let ws = planned().await;
    let kind = MissionKind::Campaign {
        slug: "nao-existe".into(),
    };
    assert!(
        MissionTools::new(ws, kind, ToolSettings::default(), None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn every_tool_schema_is_portable_across_providers() {
    let ws = planned().await;
    let mut all = plan_tools(&ws).await.specs();
    all.extend(campaign_tools(&ws, "vinellu-catalogo").await.specs());
    for spec in all {
        let bad = schema::non_portable_keywords(&spec.input_schema);
        assert!(bad.is_empty(), "{}: {bad:?}", spec.name);
        assert_eq!(spec.input_schema["type"], "object", "{}", spec.name);
        assert!(!spec.description.is_empty(), "{}", spec.name);
    }
}

// ---- plan tools ----

#[tokio::test]
async fn get_business_reports_profile_budget_and_rules() {
    let ws = shared();
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(!out.is_error);
    let r = &out.content["result"];
    assert_eq!(r["business"]["name"], "Vinellu");
    assert_eq!(r["budget"]["daily"], 50.0);
    assert_eq!(r["budget"]["currency"], "BRL");
    assert_eq!(r["rules"]["headline_max_chars"], 30);
    assert_eq!(
        r["rules"]["campaign_kinds"]["search"]["bid_strategies"],
        json!(["manual_cpc"])
    );
    assert_eq!(r["image_campaigns"]["available"], false);
    assert!(r.get("research").is_none(), "no notes, no key");
}

#[tokio::test]
async fn get_business_carries_the_research_notes() {
    let mut input = testutil::input();
    input.research = "# Research\n\nPeople search labels by name.".into();
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert_eq!(
        out.content["result"]["research"],
        "# Research\n\nPeople search labels by name."
    );
}

#[tokio::test]
async fn query_catalog_filters_and_paginates() {
    let ws = shared();
    let t = plan_tools(&ws).await;
    let all = t.call("query_catalog", json!({})).await;
    assert_eq!(all.content["result"]["total"], 3);
    assert_eq!(
        all.content["result"]["categories"],
        json!([{"name": "alentejo", "count": 1}, {"name": "malbec", "count": 2}])
    );
    let by_cat = t.call("query_catalog", json!({"category": "malbec"})).await;
    assert_eq!(by_cat.content["result"]["total"], 2);
    let by_text = t.call("query_catalog", json!({"contains": "CARTU"})).await;
    assert_eq!(by_text.content["result"]["items"][0]["id"], "cartuxa");
    let page = t
        .call("query_catalog", json!({"offset": 1, "limit": 1}))
        .await;
    assert_eq!(page.content["result"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(page.content["result"]["items"][0]["id"], "luigi-bosca");
}

#[tokio::test]
async fn set_brand_kit_stores_valid_kit() {
    let ws = shared();
    let out = plan_tools(&ws)
        .await
        .call("set_brand_kit", brand_kit_args())
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(
        ws.lock()
            .await
            .account
            .brand_kit
            .as_ref()
            .unwrap()
            .headlines
            .len(),
        10
    );
}

#[tokio::test]
async fn set_brand_kit_needs_two_to_five_differentiators() {
    let ws = shared();
    let t = plan_tools(&ws).await;
    for (n, ok) in [(1, false), (2, true), (5, true), (6, false)] {
        let mut a = brand_kit_args();
        a["differentiators"] = json!(texts("Diferencial", n));
        let out = t.call("set_brand_kit", a).await;
        assert_eq!(!out.is_error, ok, "{n} differentiators: {}", out.content);
        if !ok {
            assert_eq!(error_codes(&out), ["E13"]);
        }
    }
    let mut missing = brand_kit_args();
    missing.as_object_mut().unwrap().remove("differentiators");
    assert!(t.call("set_brand_kit", missing).await.is_error);
    let guard = ws.lock().await;
    let kit = guard.account.brand_kit.as_ref().unwrap();
    assert_eq!(kit.differentiators.len(), 5, "the last valid kit stays");
}

#[tokio::test]
async fn get_brief_carries_the_differentiators() {
    let ws = planned().await;
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("get_brief", json!({}))
        .await;
    let d = &out.content["result"]["brand_kit"]["differentiators"];
    assert_eq!(d[0], "Reviews de quem provou o vinho", "{}", out.content);
}

#[tokio::test]
async fn get_brief_says_how_many_specific_texts_an_ad_group_needs() {
    let ws = planned().await;
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("get_brief", json!({}))
        .await;
    // The kit has 10 headlines and 3 descriptions: 5 and 1 more reach 15 and 4.
    let need = &out.content["result"]["rsa_needed"];
    assert_eq!(need["specific_headlines"], 5, "{}", out.content);
    assert_eq!(need["specific_descriptions"], 1, "{}", out.content);
}

#[tokio::test]
async fn upsert_ad_group_records_the_main_keyword_and_refuses_another_first_headline() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"][0] = json!("Vale a pena abrir");
    let out = t.call("upsert_ad_group", a).await;
    assert!(
        error_codes(&out).contains(&"E36".to_string()),
        "{}",
        out.content
    );
    assert!(ws.lock().await.account.campaigns[0].ad_groups.is_empty());
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    assert_eq!(
        guard.account.campaigns[0].ad_groups[0].main_keyword,
        "alamos malbec"
    );
}

#[tokio::test]
async fn set_brand_kit_rejects_long_headline_and_keeps_previous_kit() {
    let ws = shared();
    let t = plan_tools(&ws).await;
    t.call("set_brand_kit", brand_kit_args()).await;
    let mut bad = brand_kit_args();
    bad["headlines"][0] = json!("x".repeat(31));
    let out = t.call("set_brand_kit", bad).await;
    assert!(out.is_error);
    assert!(error_codes(&out).contains(&"E01".to_string()));
    assert_eq!(
        ws.lock()
            .await
            .account
            .brand_kit
            .as_ref()
            .unwrap()
            .headlines[0],
        "Reviews reais de vinhos"
    );
}

#[tokio::test]
async fn set_account_plan_resolves_urls_and_slugs() {
    let ws = planned().await;
    let guard = ws.lock().await;
    let camps = &guard.account.campaigns;
    assert_eq!(camps.len(), 2);
    assert_eq!(camps[0].slug, "vinellu-catalogo");
    assert_eq!(camps[0].daily_budget.0, 3000);
    assert_eq!(
        camps[0].planned_ad_groups[0].final_url,
        "https://vinellu.com/w/alamos"
    );
    assert_eq!(
        camps[0].planned_ad_groups[1].final_url,
        "https://vinellu.com/w/luigi"
    );
    assert_eq!(
        camps[1].planned_ad_groups[0].final_url,
        "https://vinellu.com"
    );
}

#[tokio::test]
async fn a_search_plan_takes_maximize_clicks_with_or_without_a_cap() {
    for (cap, want) in [
        (Some(1.2), Some(crate::money::Cents(120))),
        (Some(3.0), Some(crate::money::Cents(300))),
        (None, None),
    ] {
        let ws = shared();
        let t = plan_tools(&ws).await;
        assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
        let mut p = plan_args();
        p["campaigns"][0]["bid_strategy"] = json!({"type": "maximize_clicks"});
        if let Some(cap) = cap {
            p["campaigns"][0]["bid_strategy"]["max_cpc"] = json!(cap);
        }
        let out = t.call("set_account_plan", p).await;
        assert!(!out.is_error, "{cap:?}: {}", out.content);
        let w = ws.lock().await;
        assert_eq!(
            w.account.campaigns[0].bid_strategy,
            crate::google::BidStrategy::MaximizeClicks { max_cpc: want }
        );
        assert_eq!(
            w.account.campaigns[1].bid_strategy,
            crate::google::BidStrategy::ManualCpc
        );
    }
}

#[test]
fn the_cap_is_an_optional_plain_number_in_the_schema() {
    let spec = plan::specs()
        .into_iter()
        .find(|s| s.name == "set_account_plan")
        .unwrap();
    let text = spec.input_schema.to_string();
    let bid = &spec.input_schema["properties"]["campaigns"]["items"]["properties"]["bid_strategy"];
    assert_eq!(bid["properties"]["max_cpc"]["type"], "number", "{text}");
    assert!(
        bid["properties"]["max_cpc"].get("default").is_none(),
        "{text}"
    );
    let required = bid["required"].as_array().unwrap();
    assert!(!required.iter().any(|r| r == "max_cpc"), "{text}");
}

#[tokio::test]
async fn a_bad_cpc_cap_is_refused_and_keeps_state() {
    let ws = planned().await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let cases: Vec<(&str, Value, &str, &str)> = vec![
        ("zero", json!(0), "E11", "campaigns[0].bid_strategy.max_cpc"),
        (
            "negative",
            json!(-1),
            "E11",
            "campaigns[0].bid_strategy.max_cpc",
        ),
        (
            "three decimals",
            json!(1.234),
            "E11",
            "campaigns[0].bid_strategy.max_cpc",
        ),
        (
            "above budget.max_cpc",
            json!(3.01),
            "E11",
            "campaigns[0].bid_strategy",
        ),
    ];
    for (label, cap, code, path) in cases {
        let mut p = plan_args();
        p["campaigns"][0]["bid_strategy"] = json!({"type": "maximize_clicks", "max_cpc": cap});
        let out = t.call("set_account_plan", p).await;
        assert!(out.is_error, "{label}");
        assert!(
            error_codes(&out).contains(&code.to_string()),
            "{label}: {}",
            out.content
        );
        assert!(
            out.content.to_string().contains(path),
            "{label}: {}",
            out.content
        );
        assert_eq!(
            ws.lock().await.account,
            before,
            "{label} mutated the workspace"
        );
    }
}

#[tokio::test]
async fn a_cpc_cap_outside_search_maximize_clicks_is_unsupported() {
    let ws = planned().await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let mut p = plan_args();
    p["campaigns"][0]["bid_strategy"] = json!({"type": "manual_cpc", "max_cpc": 1.2});
    let out = t.call("set_account_plan", p).await;
    assert!(out.is_error);
    assert!(
        error_codes(&out).contains(&"UNSUPPORTED".to_string()),
        "{}",
        out.content
    );
    assert!(
        out.content
            .to_string()
            .contains("campaigns[0].bid_strategy.max_cpc"),
        "{}",
        out.content
    );
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn set_account_plan_rejects_bad_plans_and_keeps_state() {
    let ws = planned().await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let cases: Vec<Case> = vec![
        (
            "budget sum",
            Box::new(|p| p["campaigns"][0]["daily_budget"] = json!(10.0)),
            "E06",
        ),
        (
            "unknown entity",
            Box::new(|p| p["campaigns"][0]["ad_groups"][0]["entity_ids"] = json!(["x"])),
            "E12",
        ),
        (
            "foreign url",
            Box::new(|p| {
                p["campaigns"][0]["ad_groups"][0]["final_url"] = json!("https://evil.com")
            }),
            "E07",
        ),
        (
            "unsupported bid",
            Box::new(|p| p["campaigns"][0]["bid_strategy"]["type"] = json!("maximize_conversions")),
            "UNSUPPORTED",
        ),
        (
            "three decimals",
            Box::new(|p| p["campaigns"][0]["daily_budget"] = json!(30.123)),
            "E06",
        ),
        (
            "duplicate names",
            Box::new(|p| p["campaigns"][1]["name"] = json!("Vinellu - Catalogo")),
            "E12",
        ),
    ];
    for (label, mutate, code) in cases {
        let mut p = plan_args();
        mutate(&mut p);
        let out = t.call("set_account_plan", p).await;
        assert!(out.is_error, "{label}");
        assert!(
            error_codes(&out).contains(&code.to_string()),
            "{label}: {:?}",
            error_codes(&out)
        );
        assert_eq!(
            ws.lock().await.account,
            before,
            "{label} mutated the workspace"
        );
    }
}

#[tokio::test]
async fn set_account_plan_enforces_the_strategy_share_and_keeps_state() {
    let mut input = testutil::input();
    input.strategy = Some(crate::input::strategy::Strategy {
        name: "profitability".into(),
        intent: crate::input::strategy::StrategyIntent::Purchase,
        products: vec!["https://vinellu.com/w/alamos".into()],
        min_share: 80,
        prose: String::new(),
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = plan_tools(&ws).await;
    // The catalog campaign mixes two items, so no campaign only holds the product.
    let out = t.call("set_account_plan", plan_args()).await;
    assert!(out.is_error);
    assert!(error_codes(&out).contains(&"E33".to_string()));
    assert!(ws.lock().await.account.campaigns.is_empty());
}

#[tokio::test]
async fn a_live_plan_below_the_strategy_share_is_a_warning_and_is_stored() {
    let mut input = testutil::input();
    input.strategy = Some(crate::input::strategy::Strategy {
        name: "profitability".into(),
        intent: crate::input::strategy::StrategyIntent::Purchase,
        products: vec!["https://vinellu.com/w/alamos".into()],
        min_share: 80,
        prose: String::new(),
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    ws.lock().await.live = Some(crate::perf::Live {
        baseline: Default::default(),
        performance: Default::default(),
    });
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", plan_args())
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(warning_codes(&out).contains(&"W14".to_string()));
    assert_eq!(ws.lock().await.account.campaigns.len(), 2);
}

#[tokio::test]
async fn get_business_and_get_brief_carry_the_strategy() {
    let ws = shared();
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(out.content["result"].get("strategy").is_none());

    let mut input = testutil::input();
    input.strategy = Some(crate::input::strategy::Strategy {
        name: "profitability".into(),
        intent: crate::input::strategy::StrategyIntent::Purchase,
        products: vec!["https://vinellu.com/w/alamos".into()],
        min_share: 80,
        prose: "Sell the Alamos.".into(),
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let s = &out.content["result"]["strategy"];
    assert_eq!(s["name"], "profitability");
    assert_eq!(s["intent"], "purchase");
    assert_eq!(s["min_share"], 80);
    assert_eq!(s["product_ids"], json!(["alamos-malbec"]));
    assert_eq!(s["prose"], "Sell the Alamos.");

    let args = json!({"campaigns": [
        {"name": "Alamos", "intent": "catalog", "daily_budget": 40.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "r",
         "ad_groups": [{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]},
        {"name": "Mix", "intent": "generic", "daily_budget": 10.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "r",
         "ad_groups": [{"name": "mix", "theme": "mix", "entity_ids": ["alamos-malbec", "luigi-bosca"]}]}
    ]});
    let out = plan_tools(&ws).await.call("set_account_plan", args).await;
    assert!(!out.is_error, "{}", out.content);
    for (slug, expected) in [("alamos", true), ("mix", false)] {
        let out = campaign_tools(&ws, slug)
            .await
            .call("get_brief", json!({}))
            .await;
        let s = &out.content["result"]["strategy"];
        assert_eq!(s["intent"], "purchase");
        assert_eq!(s["product_campaign"], expected, "{slug}");
        assert_eq!(s["prose"], "Sell the Alamos.");
    }
}

#[tokio::test]
async fn set_account_plan_with_six_campaigns_is_too_many() {
    let ws = shared();
    let camps: Vec<Value> = (0..6)
        .map(|i| json!({"name": format!("C{i}"), "intent": "generic", "daily_budget": 8.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "r", "ad_groups": [{"name": "g", "theme": "t", "entity_ids": []}]}))
        .collect();
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", json!({"campaigns": camps}))
        .await;
    assert!(error_codes(&out).contains(&"E13".to_string()));
}

#[tokio::test]
async fn plan_finish_needs_kit_and_plan() {
    let ws = shared();
    let t = plan_tools(&ws).await;
    assert!(t.call("finish", json!({})).await.is_error);
    assert!(!t.finished());
    t.call("set_brand_kit", brand_kit_args()).await;
    assert!(t.call("finish", json!({})).await.is_error);
    t.call("set_account_plan", plan_args()).await;
    assert!(!t.call("finish", json!({})).await.is_error);
    assert!(t.finished());
}

// ---- campaign tools ----

#[tokio::test]
async fn get_brief_is_scoped_to_its_campaign() {
    let ws = planned().await;
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("get_brief", json!({}))
        .await;
    assert!(!out.is_error);
    let r = &out.content["result"];
    assert_eq!(r["campaign"]["name"], "Vinellu - Catalogo");
    assert_eq!(r["campaign"]["daily_budget"], 30.0);
    assert_eq!(
        r["campaign"]["planned_ad_groups"].as_array().unwrap().len(),
        2
    );
    assert_eq!(r["entities"][0]["id"], "alamos-malbec");
    assert_eq!(r["brand_kit"]["headlines"].as_array().unwrap().len(), 10);
    assert!(!out.content.to_string().contains("Vinellu - Marca"));
}

#[tokio::test]
async fn upsert_ad_group_expands_keywords_and_stores_in_plan_order() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let out = t.call("upsert_ad_group", ad_group_args("luigi")).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        !t.call("upsert_ad_group", ad_group_args("alamos"))
            .await
            .is_error
    );
    let guard = ws.lock().await;
    let c = &guard.account.campaigns[0];
    assert_eq!(
        c.ad_groups
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>(),
        ["alamos", "luigi"]
    );
    // The one-word head 'alamos' is exact only: as phrase it would match any search with it.
    assert_eq!(c.ad_groups[0].keywords.len(), 5 + 2);
    assert_eq!(c.ad_groups[0].default_cpc.0, 150);
    assert_eq!(c.ad_groups[0].final_url, "https://vinellu.com/w/alamos");
    assert_eq!(c.ad_groups[0].rsa.path2, None);
    assert!(out.summary.contains("luigi"), "{}", out.summary);
}

#[tokio::test]
async fn one_word_heads_stay_phrase_only_in_brand_campaigns() {
    let ws = planned().await;
    let mut a = ad_group_args("marca");
    a["keywords"]["variants"] = json!(["vinellu"]);
    a["rsa"]["headlines"] = json!([
        "Vinellu",
        "Vinellu review",
        "Vinellu safra",
        "Vale a pena provar",
        "Compare antes de abrir"
    ]);
    let out = campaign_tools(&ws, "vinellu-marca")
        .await
        .call("upsert_ad_group", a)
        .await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let marca = &guard.account.campaigns[1].ad_groups[0];
    assert!(
        marca
            .keywords
            .iter()
            .any(|k| k.text == "vinellu" && k.match_type == MatchType::Phrase)
    );
}

#[tokio::test]
async fn variants_about_different_things_are_refused_e26() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut mixed = ad_group_args("alamos");
    mixed["keywords"]["variants"] = json!(["malbec", "cabernet sauvignon", "merlot"]);
    mixed["rsa"]["headlines"] = json!([
        "Malbec",
        "Malbec review",
        "Malbec safra",
        "Vale a pena provar",
        "Compare antes de abrir"
    ]);
    let out = t.call("upsert_ad_group", mixed).await;
    assert_eq!(error_codes(&out), ["E26"], "{}", out.content);
    assert!(
        out.content.to_string().contains("extra"),
        "says where synonyms go"
    );
    assert!(
        ws.lock().await.account.campaigns[0].ad_groups.is_empty(),
        "a refused call changes nothing"
    );

    let mut spellings = ad_group_args("alamos");
    spellings["keywords"]["variants"] = json!([
        "cabernet sauvignon",
        "Cabernét",
        "cab sauvignon",
        "cs",
        "cabernetsauvignon"
    ]);
    spellings["rsa"]["headlines"] = json!([
        "Cabernet Sauvignon",
        "Cabernet Sauvignon review",
        "Cabernét safra",
        "Vale a pena provar",
        "Compare antes de abrir"
    ]);
    let out = t.call("upsert_ad_group", spellings).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn upsert_ad_group_replaces_the_same_name() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    t.call("upsert_ad_group", ad_group_args("alamos")).await;
    let mut again = ad_group_args("alamos");
    again["default_cpc"] = json!(2.0);
    assert!(!t.call("upsert_ad_group", again).await.is_error);
    let guard = ws.lock().await;
    assert_eq!(guard.account.campaigns[0].ad_groups.len(), 1);
    assert_eq!(guard.account.campaigns[0].ad_groups[0].default_cpc.0, 200);
}

#[tokio::test]
async fn upsert_ad_group_errors_do_not_mutate() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let cases: Vec<Case> = vec![
        (
            "unplanned name",
            Box::new(|a| a["name"] = json!("inventado")),
            "E12",
        ),
        (
            "long headline",
            Box::new(|a| a["rsa"]["headlines"][0] = json!("x".repeat(31))),
            "E01",
        ),
        (
            "seven variants",
            Box::new(|a| a["keywords"]["variants"] = json!(["a", "b", "c", "d", "e", "f", "g"])),
            "E13",
        ),
        (
            "bad keyword char",
            Box::new(|a| a["keywords"]["variants"] = json!(["alamos (tinto)"])),
            "E08",
        ),
        (
            "cpc above cap",
            Box::new(|a| a["default_cpc"] = json!(3.5)),
            "E11",
        ),
        (
            "negative blocks keyword",
            Box::new(|a| a["negatives"] = json!([{"text": "review", "match": "phrase"}])),
            "E09",
        ),
        (
            "avoid term",
            Box::new(|a| a["rsa"]["descriptions"][0] = json!("O melhor do mundo em vinhos")),
            "E05",
        ),
    ];
    for (label, mutate, code) in cases {
        let mut a = ad_group_args("alamos");
        mutate(&mut a);
        let out = t.call("upsert_ad_group", a).await;
        assert!(out.is_error, "{label}");
        assert!(
            error_codes(&out).contains(&code.to_string()),
            "{label}: {:?}",
            error_codes(&out)
        );
        assert!(
            ws.lock().await.account.campaigns[0].ad_groups.is_empty(),
            "{label} mutated the workspace"
        );
    }
}

#[tokio::test]
async fn keep_headlines_and_descriptions_carry_texts_of_the_old_ad_verbatim() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    assert!(
        !t.call("upsert_ad_group", ad_group_args("alamos"))
            .await
            .is_error
    );
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Compare antes de abrir"
    ]);
    a["rsa"]["descriptions"] = json!(["Outra descricao nova"]);
    a["rsa"]["keep_headlines"] = json!(["vale a pena provar", "Compare antes de abrir"]);
    a["rsa"]["keep_descriptions"] = json!(["Descricao do grupo para teste"]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let rsa = &guard.account.campaigns[0].ad_groups[0].rsa;
    assert_eq!(
        rsa.headlines,
        [
            "alamos malbec",
            "alamos malbec review",
            "alamos malbec safra",
            "Compare antes de abrir",
            "Vale a pena provar"
        ],
        "kept text keeps the old spelling and is not repeated"
    );
    assert_eq!(
        rsa.descriptions,
        ["Outra descricao nova", "Descricao do grupo para teste"]
    );
}

#[tokio::test]
async fn a_pin_with_no_numbers_behind_it_is_refused_e48() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headline_pins"] = json!([{"text": "Vale a pena provar", "position": 2}]);
    let out = t.call("upsert_ad_group", a).await;
    assert_eq!(error_codes(&out), ["E48"], "{}", out.content);
    assert!(ws.lock().await.account.campaigns[0].ad_groups.is_empty());
}

/// The live fixture whose winner "Compare antes de abrir" has these numbers and no pin.
async fn live_winner(clicks: u64, conversions: f64) -> SharedWorkspace {
    let ws = live_with_assets(false).await;
    {
        let mut guard = ws.lock().await;
        let p = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
        let best = &mut p.ad_groups[0].assets[0];
        best.pinned = None;
        best.clicks = clicks;
        best.conversions = conversions;
    }
    ws
}

fn winner_args(position: u8) -> Value {
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Compare antes de abrir",
        "Texto novo diferente"
    ]);
    a["rsa"]["headline_pins"] = json!([{"text": "Compare antes de abrir", "position": position}]);
    a
}

#[tokio::test]
async fn pinning_needs_the_clicks_and_conversions_that_judge_an_ad() {
    let cases: &[(&str, u64, f64, &[&str])] = &[
        ("enough numbers", 120, 12.0, &[]),
        ("too few clicks", 99, 12.0, &["E48"]),
        ("too few conversions", 300, 9.0, &["E48"]),
    ];
    for (label, clicks, conversions, want) in cases {
        let ws = live_winner(*clicks, *conversions).await;
        let t = live_detail(&ws).await;
        let out = t.call("upsert_ad_group", winner_args(2)).await;
        assert_eq!(error_codes(&out), *want, "{label}: {}", out.content);
    }
}

#[tokio::test]
async fn a_pin_the_live_ad_already_has_needs_no_numbers() {
    // live_with_assets: the winner is pinned to 2 in the Assets report, with no clicks.
    let ws = live_with_assets(false).await;
    let t = live_detail(&ws).await;
    let out = t.call("upsert_ad_group", winner_args(2)).await;
    assert!(!out.is_error, "{}", out.content);
    let out = t.call("upsert_ad_group", winner_args(3)).await;
    assert_eq!(error_codes(&out), ["E48"], "a new position is a new pin");
}

#[tokio::test]
async fn a_restored_pin_never_fills_the_last_free_position() {
    let ws = live_with_assets(false).await;
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        let rsa = &mut live.baseline.campaigns[0].ad_groups[0].rsa;
        let pin = |text: &str, position| crate::google::Pin {
            text: text.into(),
            position,
        };
        rsa.headline_pins = vec![
            pin("alamos malbec", 1),
            pin("alamos malbec review", 2),
            pin("alamos malbec safra", 3),
        ];
    }
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Compare antes de abrir",
        "Texto novo diferente"
    ]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let positions: Vec<u8> = guard.account.campaigns[0].ad_groups[0]
        .rsa
        .headline_pins
        .iter()
        .map(|p| p.position)
        .collect();
    assert_eq!(positions, [1, 2], "the pin at 3 is dropped, its text stays");
}

#[tokio::test]
async fn restored_pins_leave_position_1_to_the_main_keyword() {
    let ws = live_with_assets(false).await;
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        let rsa = &mut live.baseline.campaigns[0].ad_groups[0].rsa;
        let pin = |text: &str, position| crate::google::Pin {
            text: text.into(),
            position,
        };
        rsa.headline_pins = vec![
            pin("Compare antes de abrir", 1),
            pin("alamos malbec review", 2),
            pin("alamos malbec safra", 3),
        ];
    }
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Compare antes de abrir",
        "Texto novo diferente"
    ]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let pins: Vec<(String, u8)> = guard.account.campaigns[0].ad_groups[0]
        .rsa
        .headline_pins
        .iter()
        .map(|p| (p.text.clone(), p.position))
        .collect();
    assert_eq!(
        pins,
        [
            ("Compare antes de abrir".to_string(), 2),
            ("alamos malbec review".to_string(), 2),
            ("alamos malbec safra".to_string(), 3),
        ],
        "the winner without the keyword moves to 2 and position 1 stays free"
    );
}

#[tokio::test]
async fn keep_and_pin_errors_do_not_mutate() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    t.call("upsert_ad_group", ad_group_args("alamos")).await;
    let before = ws.lock().await.account.campaigns[0].ad_groups[0].clone();
    let cases: Vec<Case> = vec![
        (
            "kept headline the old ad never had",
            Box::new(|a| a["rsa"]["keep_headlines"] = json!(["Texto que nunca existiu"])),
            "E39",
        ),
        (
            "kept description the old ad never had",
            Box::new(|a| a["rsa"]["keep_descriptions"] = json!(["Descricao que nunca existiu"])),
            "E39",
        ),
        (
            "pin of a text that is not in the ad",
            Box::new(|a| {
                a["rsa"]["headline_pins"] = json!([{"text": "Outro texto", "position": 1}])
            }),
            "E39",
        ),
        (
            "headline pin at position 4",
            Box::new(|a| {
                a["rsa"]["headline_pins"] = json!([{"text": "Vale a pena provar", "position": 4}])
            }),
            "E38",
        ),
        (
            "description pin at position 3",
            Box::new(|a| {
                a["rsa"]["description_pins"] =
                    json!([{"text": "Descricao do grupo para teste", "position": 3}])
            }),
            "E38",
        ),
    ];
    for (label, mutate, code) in cases {
        let mut a = ad_group_args("alamos");
        mutate(&mut a);
        let out = t.call("upsert_ad_group", a).await;
        assert!(out.is_error, "{label}");
        assert!(
            error_codes(&out).contains(&code.to_string()),
            "{label}: {:?}",
            error_codes(&out)
        );
        assert_eq!(
            ws.lock().await.account.campaigns[0].ad_groups[0],
            before,
            "{label} mutated the workspace"
        );
    }
}

#[tokio::test]
async fn keep_with_no_old_ad_group_is_refused() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["keep_headlines"] = json!(["Vale a pena provar"]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(out.is_error);
    assert!(error_codes(&out).contains(&"E39".to_string()));
    assert!(ws.lock().await.account.campaigns[0].ad_groups.is_empty());
}

#[tokio::test]
async fn warnings_are_returned_but_do_not_block() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"][3] = json!("Alamos Malbec vale a pena?");
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error);
    let codes: Vec<&str> = out.content["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"W01"), "{codes:?}");
}

#[tokio::test]
async fn set_campaign_negatives_blocks_existing_keywords() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    t.call("upsert_ad_group", ad_group_args("alamos")).await;
    let bad = t
        .call(
            "set_campaign_negatives",
            json!({"negatives": [{"text": "review", "match": "phrase"}]}),
        )
        .await;
    assert!(error_codes(&bad).contains(&"E09".to_string()));
    assert!(ws.lock().await.account.campaigns[0].negatives.is_empty());
    let ok = t.call("set_campaign_negatives", json!({"negatives": [{"text": "emprego", "match": "phrase"}, {"text": "vaga", "match": "phrase"}]})).await;
    assert!(!ok.is_error, "{}", ok.content);
    assert_eq!(ws.lock().await.account.campaigns[0].negatives.len(), 2);
}

fn kw_pair(text: &str, m: MatchType) -> crate::google::Keyword {
    crate::google::Keyword {
        text: text.into(),
        match_type: m,
    }
}

/// A workspace whose `business.toml` asks for two negatives and avoids the word "promo".
fn shared_with_required() -> SharedWorkspace {
    let mut input = testutil::input();
    input.campaign_negatives = vec![
        kw_pair("gratis", MatchType::Phrase),
        kw_pair("vaga", MatchType::Exact),
    ];
    input.business.avoid = vec!["promo".into()];
    Arc::new(Mutex::new(Workspace::new(input)))
}

async fn planned_with_required() -> SharedWorkspace {
    let ws = shared_with_required();
    let t = plan_tools(&ws).await;
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    assert!(!out.is_error, "{}", out.content);
    ws
}

#[tokio::test]
async fn set_account_plan_seeds_the_required_negatives() {
    let ws = planned_with_required().await;
    let guard = ws.lock().await;
    assert_eq!(guard.account.campaigns.len(), 2);
    for c in &guard.account.campaigns {
        assert_eq!(c.negatives, guard.input.campaign_negatives, "{}", c.name);
    }
}

#[tokio::test]
async fn without_required_negatives_nothing_changes() {
    let ws = planned().await;
    assert!(ws.lock().await.account.campaigns[0].negatives.is_empty());
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let brief = t.call("get_brief", json!({})).await;
    assert!(brief.content["result"].get("required_negatives").is_none());
    let business = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(
        business.content["result"]
            .get("required_negatives")
            .is_none()
    );
    assert!(
        business.content["result"]["business"]
            .get("third_party_terms")
            .is_none()
    );
}

#[tokio::test]
async fn get_business_and_get_brief_show_the_required_negatives() {
    let ws = planned_with_required().await;
    let want = json!([
        {"text": "gratis", "match_type": "phrase"},
        {"text": "vaga", "match_type": "exact"},
    ]);
    let business = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert_eq!(business.content["result"]["required_negatives"], want);
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let brief = t.call("get_brief", json!({})).await;
    assert_eq!(brief.content["result"]["required_negatives"], want);
    assert_eq!(brief.content["result"]["campaign_negatives"], want);
}

#[tokio::test]
async fn set_campaign_negatives_keeps_the_required_ones_without_duplicates() {
    let ws = planned_with_required().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let out = t
        .call("set_campaign_negatives", json!({"negatives": []}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(ws.lock().await.account.campaigns[0].negatives.len(), 2);
    let again = json!({"negatives": [
        {"text": " Gratis", "match": "phrase"}, {"text": "emprego", "match": "phrase"},
    ]});
    let out = t.call("set_campaign_negatives", again).await;
    assert!(!out.is_error, "{}", out.content);
    let negatives = ws.lock().await.account.campaigns[0].negatives.clone();
    let texts: Vec<_> = negatives.iter().map(|n| n.text.trim()).collect();
    assert_eq!(texts, [" Gratis".trim(), "emprego", "vaga"]);
}

#[tokio::test]
async fn upsert_ad_group_names_the_required_negative_that_blocks_a_keyword() {
    let ws = planned_with_required().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["keywords"]["modifiers"] = json!(["gratis"]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(
        error_codes(&out).contains(&"E09".to_string()),
        "{}",
        out.content
    );
    let text = out.content.to_string();
    assert!(text.contains("required negative 'gratis'"), "{text}");
    assert!(ws.lock().await.account.campaigns[0].ad_groups.is_empty());
}

#[tokio::test]
async fn upsert_ad_group_refuses_a_keyword_with_an_avoided_term() {
    let ws = planned_with_required().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut a = ad_group_args("alamos");
    a["keywords"]["modifiers"] = json!(["Promo"]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(
        error_codes(&out).contains(&"E50".to_string()),
        "{}",
        out.content
    );
    assert!(out.content.to_string().contains("avoided term 'promo'"));
    assert!(ws.lock().await.account.campaigns[0].ad_groups.is_empty());
    let ok = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(!ok.is_error, "{}", ok.content);
}

#[tokio::test]
async fn set_assets_validates_urls_and_descriptions() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let mut bad_url = assets_args();
    bad_url["sitelinks"][0]["url"] = json!("https://vinellu.com/inventada");
    assert!(error_codes(&t.call("set_assets", bad_url).await).contains(&"E07".to_string()));
    let mut one_desc = assets_args();
    one_desc["sitelinks"][0]["description1"] = json!("so uma descricao");
    assert!(error_codes(&t.call("set_assets", one_desc).await).contains(&"E14".to_string()));
    assert!(ws.lock().await.account.campaigns[0].assets.is_none());
    let ok = t.call("set_assets", assets_args()).await;
    assert!(!ok.is_error, "{}", ok.content);
    assert_eq!(
        ws.lock().await.account.campaigns[0]
            .assets
            .as_ref()
            .unwrap()
            .sitelinks
            .len(),
        4
    );
}

#[tokio::test]
async fn validate_lists_what_is_missing() {
    let ws = planned().await;
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("validate", json!({}))
        .await;
    assert!(!out.is_error);
    assert!(
        out.content["result"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "E12")
    );
}

#[tokio::test]
async fn campaign_finish_requires_every_ad_group_and_assets() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    assert!(t.call("finish", json!({})).await.is_error);
    t.call("upsert_ad_group", ad_group_args("alamos")).await;
    t.call("upsert_ad_group", ad_group_args("luigi")).await;
    let no_assets = t.call("finish", json!({})).await;
    assert!(no_assets.is_error, "assets are required");
    assert!(!t.finished());
    t.call("set_assets", assets_args()).await;
    let done = t.call("finish", json!({})).await;
    assert!(!done.is_error, "{}", done.content);
    assert!(t.finished());
}

#[tokio::test]
async fn campaign_tools_cannot_touch_another_campaign() {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-marca").await;
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(
        error_codes(&out).contains(&"E12".to_string()),
        "alamos belongs to the other campaign"
    );
    assert!(
        ws.lock()
            .await
            .account
            .campaigns
            .iter()
            .all(|c| c.ad_groups.is_empty())
    );
}

#[tokio::test]
async fn mutations_are_persisted_when_a_path_is_given() {
    let ws = planned().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.json");
    let kind = MissionKind::Campaign {
        slug: "vinellu-catalogo".into(),
    };
    let t = MissionTools::new(ws, kind, ToolSettings::default(), Some(path.clone()))
        .await
        .unwrap();
    assert!(
        !t.call("upsert_ad_group", ad_group_args("alamos"))
            .await
            .is_error
    );
    let loaded = Workspace::load(&path).unwrap();
    assert_eq!(loaded.account.campaigns[0].ad_groups[0].name, "alamos");
}

// ---- image campaigns ----

fn image_input() -> crate::input::Input {
    let mut i = testutil::input();
    i.logo = Some("/tmp/logo.png".into());
    i.business.conversion_tracking = true;
    i.catalog[0].image = Some("https://cdn.vinellu.com/alamos.jpg".into());
    i
}

fn image_settings() -> ToolSettings {
    ToolSettings {
        image_model: true,
        ..ToolSettings::default()
    }
}

fn image_plan_args() -> Value {
    json!({"campaigns": [
        {"name": "Vinellu - Busca", "intent": "catalog", "daily_budget": 30.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "demanda existente",
         "ad_groups": [{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]},
        {"name": "Vinellu - PMax", "kind": "performance_max", "intent": "generic", "daily_budget": 20.0,
         "bid_strategy": {"type": "maximize_conversions"}, "rationale": "escala",
         "ad_groups": [{"name": "tintos", "theme": "vinhos tintos", "entity_ids": ["alamos-malbec"]}]}
    ]})
}

async fn image_planned() -> SharedWorkspace {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(image_input())));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", image_plan_args()).await;
    assert!(!out.is_error, "{}", out.content);
    ws
}

async fn pmax_tools(ws: &SharedWorkspace) -> MissionTools {
    let kind = MissionKind::Campaign {
        slug: "vinellu-pmax".into(),
    };
    MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap()
}

fn asset_group_args() -> Value {
    json!({"name": "tintos", "business_name": "Vinellu",
           "headlines": texts("Titulo", 5), "long_headlines": ["Descubra o vinho certo pra cada jantar"],
           "descriptions": ["Reviews reais de vinhos", "Veja safras, notas e harmonizacoes no app"],
           "search_themes": ["vinho tinto"]})
}

fn briefs_args() -> Value {
    let prompt = "Photo of a glass of red wine on a wooden table at dinner, warm light";
    json!({"asset_group": "tintos", "images": [
        {"id": "mesa", "ratio": "landscape", "prompt": prompt, "reference": "alamos-malbec"},
        {"id": "taca", "ratio": "square", "prompt": prompt},
        {"id": "pessoa", "ratio": "portrait", "prompt": prompt}
    ]})
}

#[tokio::test]
async fn plan_accepts_image_kinds_with_a_model_and_a_logo() {
    let ws = image_planned().await;
    let account = ws.lock().await.account.clone();
    assert_eq!(
        account.campaigns[1].kind,
        crate::google::CampaignKind::PerformanceMax
    );
    assert_eq!(
        account.campaigns[1].bid_strategy,
        crate::google::BidStrategy::MaximizeConversions
    );
}

#[tokio::test]
async fn plan_refuses_image_kinds_without_model_or_logo_and_says_why() {
    for (model, logo) in [(false, true), (true, false)] {
        let mut input = image_input();
        if !logo {
            input.logo = None;
        }
        let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
        let settings = ToolSettings {
            image_model: model,
            ..ToolSettings::default()
        };
        let t = MissionTools::new(ws.clone(), MissionKind::Plan, settings, None)
            .await
            .unwrap();
        let business = t.call("get_business", json!({})).await;
        assert_eq!(
            business.content["result"]["image_campaigns"]["available"],
            false
        );
        let out = t.call("set_account_plan", image_plan_args()).await;
        assert!(error_codes(&out).contains(&"UNSUPPORTED".to_string()));
        assert!(ws.lock().await.account.campaigns.is_empty());
    }
}

/// An optimize workspace without an image model whose base run is `image_planned`'s account.
async fn optimize_without_model() -> (SharedWorkspace, MissionTools) {
    let base = image_planned().await.lock().await.account.clone();
    let mut ws = Workspace::new(image_input());
    ws.live = Some(crate::perf::Live {
        baseline: base,
        performance: Default::default(),
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(ws));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, ToolSettings::default(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    (ws, t)
}

#[tokio::test]
async fn optimize_keeps_an_image_campaign_of_the_base_run_without_a_model() {
    let (ws, t) = optimize_without_model().await;
    let out = t.call("set_account_plan", image_plan_args()).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(ws.lock().await.account.campaigns.len(), 2);
}

#[tokio::test]
async fn optimize_get_business_lists_the_image_campaigns_it_keeps_without_a_model() {
    let (_, t) = optimize_without_model().await;
    let business = t.call("get_business", json!({})).await;
    let image = &business.content["result"]["image_campaigns"];
    assert_eq!(image["available"], false);
    assert!(!image["keep_existing"].as_array().unwrap().is_empty());
    assert!(business.content["result"]["app_campaigns"]["keep_existing"].is_null());
}

#[tokio::test]
async fn optimize_refuses_a_new_image_campaign_without_a_model() {
    let (ws, t) = optimize_without_model().await;
    let mut args = image_plan_args();
    args["campaigns"].as_array_mut().unwrap().push(
        json!({"name": "Vinellu - Feed", "kind": "demand_gen", "intent": "generic", "daily_budget": 10.0,
               "bid_strategy": {"type": "maximize_conversions"}, "rationale": "novo",
               "ad_groups": [{"name": "feed", "theme": "feed", "entity_ids": ["alamos-malbec"]}]}),
    );
    let out = t.call("set_account_plan", args).await;
    assert!(out.is_error);
    assert!(error_codes(&out).contains(&"UNSUPPORTED".to_string()));
    assert!(out.content.to_string().contains("no image model"));
    assert!(ws.lock().await.account.campaigns.is_empty());
}

#[tokio::test]
async fn optimize_refuses_a_base_name_with_another_image_kind_without_a_model() {
    let (_, t) = optimize_without_model().await;
    let mut args = image_plan_args();
    args["campaigns"][1]["kind"] = json!("demand_gen");
    let out = t.call("set_account_plan", args).await;
    assert!(error_codes(&out).contains(&"UNSUPPORTED".to_string()));
}

#[tokio::test]
async fn plan_refuses_a_bid_that_does_not_fit_the_kind() {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(image_input())));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let mut p = image_plan_args();
    p["campaigns"][1]["bid_strategy"]["type"] = json!("manual_cpc");
    let out = t.call("set_account_plan", p).await;
    assert!(
        error_codes(&out).contains(&"E17".to_string()),
        "{:?}",
        error_codes(&out)
    );
}

#[tokio::test]
async fn image_campaign_toolset_is_exactly_the_documented_tools() {
    let ws = image_planned().await;
    let names: Vec<String> = pmax_tools(&ws)
        .await
        .specs()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(
        names,
        [
            "get_brief",
            "upsert_asset_group",
            "set_image_briefs",
            "validate",
            "finish"
        ]
    );
    for spec in pmax_tools(&ws).await.specs() {
        let bad = schema::non_portable_keywords(&spec.input_schema);
        assert!(bad.is_empty(), "{}: {bad:?}", spec.name);
    }
}

#[tokio::test]
async fn image_campaign_flow_builds_texts_and_briefs_then_finishes() {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    let brief = t.call("get_brief", json!({})).await;
    assert_eq!(brief.content["result"]["entities"][0]["has_photo"], true);
    let out = t.call("finish", json!({})).await;
    assert!(out.is_error, "finish before building");
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert!(!out.is_error, "{}", out.content);
    let out = t.call("set_image_briefs", briefs_args()).await;
    assert!(!out.is_error, "{}", out.content);
    let out = t.call("finish", json!({})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(t.finished());
    let c = ws.lock().await.account.campaigns[1].clone();
    assert_eq!(c.asset_groups[0].images.len(), 3);
    assert_eq!(
        c.asset_groups[0].images[0].reference.as_deref(),
        Some("alamos-malbec")
    );
    assert_eq!(c.asset_groups[0].images[1].reference, None);
}

#[tokio::test]
async fn upsert_asset_group_keeps_the_briefs() {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    t.call("upsert_asset_group", asset_group_args()).await;
    t.call("set_image_briefs", briefs_args()).await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert!(!out.is_error);
    assert_eq!(
        ws.lock().await.account.campaigns[1].asset_groups[0]
            .images
            .len(),
        3
    );
}

#[tokio::test]
async fn image_tool_errors_do_not_mutate() {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    let out = t.call("set_image_briefs", briefs_args()).await;
    assert_eq!(error_codes(&out), ["E12"], "briefs before the asset group");
    t.call("upsert_asset_group", asset_group_args()).await;
    let before = ws.lock().await.account.clone();
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "not planned",
            json!({"name": "outro", "business_name": "V", "headlines": texts("T", 3), "descriptions": texts("D", 2)}),
            "E12",
        ),
        (
            "few headlines",
            json!({"name": "tintos", "business_name": "V", "headlines": texts("T", 2), "long_headlines": ["L"], "descriptions": texts("D", 2)}),
            "E13",
        ),
    ];
    for (label, args, code) in cases {
        let out = t.call("upsert_asset_group", args).await;
        assert!(
            error_codes(&out).contains(&code.to_string()),
            "{label}: {:?}",
            error_codes(&out)
        );
    }
    let mut bad = briefs_args();
    bad["images"][0]["reference"] = json!("luigi-bosca");
    assert!(error_codes(&t.call("set_image_briefs", bad).await).contains(&"E19".to_string()));
    let mut bad = briefs_args();
    bad["images"] = json!([bad["images"][0].clone()]);
    assert!(error_codes(&t.call("set_image_briefs", bad).await).contains(&"E16".to_string()));
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn required_formats_reach_the_agent_and_a_plan_without_them_is_refused() {
    let mut input = image_input();
    input.formats = vec![
        crate::google::CampaignKind::Search,
        crate::google::CampaignKind::DemandGen,
    ];
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let business = t.call("get_business", json!({})).await;
    assert_eq!(
        business.content["result"]["required_formats"],
        json!(["search", "demand_gen"])
    );
    let out = t.call("set_account_plan", image_plan_args()).await;
    assert_eq!(error_codes(&out), ["E21"], "pmax is not demand_gen");
    assert!(ws.lock().await.account.campaigns.is_empty());
    let mut p = image_plan_args();
    p["campaigns"][1]["kind"] = json!("demand_gen");
    p["campaigns"][1]["bid_strategy"]["type"] = json!("maximize_clicks");
    let out = t.call("set_account_plan", p).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn with_a_focus_every_landing_page_is_a_focus_page() {
    let mut input = testutil::input();
    input.focus = Some(crate::input::Focus {
        name: "Alamos".into(),
        urls: vec!["https://vinellu.com/w/alamos".into()],
        terms: vec![],
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = plan_tools(&ws).await;
    let business = t.call("get_business", json!({})).await;
    assert_eq!(business.content["result"]["focus"]["name"], "Alamos");
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    let codes = error_codes(&out);
    assert_eq!(codes, ["E22"], "luigi lands outside the focus: {codes:?}");
    assert!(ws.lock().await.account.campaigns.is_empty());

    let mut p = plan_args();
    p["campaigns"][0]["ad_groups"] =
        json!([{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]);
    let out = t.call("set_account_plan", p).await;
    assert!(!out.is_error, "{}", out.content);
    let plan = ws.lock().await.account.campaigns.clone();
    assert_eq!(
        plan[1].planned_ad_groups[0].final_url, "https://vinellu.com/w/alamos",
        "a group without entity lands on the focus page, not the home page"
    );
}

#[tokio::test]
async fn with_focus_terms_every_keyword_is_about_the_focus() {
    let mut input = testutil::input();
    input.focus = Some(crate::input::Focus {
        name: "Alamos".into(),
        urls: vec!["https://vinellu.com/w/alamos".into()],
        terms: vec![vec!["alamos".into(), "álamos".into()]],
    });
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = plan_tools(&ws).await;
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let mut p = plan_args();
    p["campaigns"][0]["ad_groups"] =
        json!([{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]);
    assert!(!t.call("set_account_plan", p).await.is_error);
    let c = campaign_tools(&ws, "vinellu-catalogo").await;

    let mut bare = ad_group_args("alamos");
    bare["keywords"]["variants"] = json!(["alamos malbec", "malbec"]);
    let out = c.call("upsert_ad_group", bare).await;
    assert!(
        error_codes(&out).contains(&"E23".to_string()),
        "{:?}",
        error_codes(&out)
    );
    let msgs = out.content["errors"].to_string();
    assert!(msgs.contains("'malbec' is not about the focus"), "{msgs}");

    let mut ok = ad_group_args("alamos");
    ok["keywords"]["variants"] = json!(["alamos malbec", "Álamos"]);
    let out = c.call("upsert_ad_group", ok).await;
    assert!(!out.is_error, "accents fold: {}", out.content);
}

#[tokio::test]
async fn with_images_available_a_search_only_plan_must_say_why() {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(image_input())));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    assert_eq!(error_codes(&out), ["NO_IMAGE_REASON"]);
    assert!(ws.lock().await.account.campaigns.is_empty());

    let mut p = plan_args();
    p["campaigns"][0]["rationale"] =
        json!("No image campaign: people search label names, pictures add nothing.");
    let out = t.call("set_account_plan", p).await;
    assert!(!out.is_error, "{}", out.content);

    let no_model = ToolSettings::default();
    let ws2: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(image_input())));
    let t2 = MissionTools::new(ws2, MissionKind::Plan, no_model, None)
        .await
        .unwrap();
    t2.call("set_brand_kit", brand_kit_args()).await;
    assert!(
        !t2.call("set_account_plan", plan_args()).await.is_error,
        "no images, no reason needed"
    );
}

#[tokio::test]
async fn an_app_campaign_lands_on_the_store_and_needs_no_logo() {
    let mut input = image_input();
    input.logo = None;
    input.apps = vec![crate::input::App::installs(
        crate::input::AppStore::GooglePlay,
        "com.vinellu.app",
    )];
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let business = t.call("get_business", json!({})).await;
    assert_eq!(
        business.content["result"]["app_campaigns"]["available"],
        true
    );
    assert_eq!(
        business.content["result"]["image_campaigns"]["available"], false,
        "no logo"
    );
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let mut p = image_plan_args();
    p["campaigns"][1] = json!({"name": "Vinellu - App", "kind": "app_installs", "intent": "generic", "daily_budget": 20.0,
        "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
        "ad_groups": [{"name": "app", "theme": "app de vinhos"}]});
    let out = t.call("set_account_plan", p).await;
    assert!(!out.is_error, "{}", out.content);
    let planned = ws.lock().await.account.campaigns[1].planned_ad_groups[0]
        .final_url
        .clone();
    assert_eq!(
        planned,
        "https://play.google.com/store/apps/details?id=com.vinellu.app"
    );

    let kind = MissionKind::Campaign {
        slug: "vinellu-app".into(),
    };
    let c = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    let group = json!({"name": "app", "headlines": texts("Titulo", 3), "descriptions": ["Descubra vinhos no app"]});
    assert!(!c.call("upsert_asset_group", group).await.is_error);
    let prompt = "Photo of friends at dinner looking at a phone, warm light";
    let briefs = json!({"asset_group": "app", "images": [
        {"id": "jantar", "ratio": "landscape", "prompt": prompt},
        {"id": "amigos", "ratio": "portrait", "prompt": prompt}]});
    let out = c.call("set_image_briefs", briefs).await;
    assert!(!out.is_error, "{}", out.content);
    let out = c.call("finish", json!({})).await;
    assert!(!out.is_error, "{}", out.content);
}

fn app_input() -> crate::input::Input {
    let mut input = image_input();
    input.apps = vec![crate::input::App::installs(
        crate::input::AppStore::GooglePlay,
        "com.vinellu.app",
    )];
    input
}

fn both_apps_input() -> crate::input::Input {
    let mut input = app_input();
    input.apps.push(crate::input::App::installs(
        crate::input::AppStore::AppStore,
        "6751919708",
    ));
    input
}

fn app_plan(android: Value, ios: Value) -> Value {
    let app = |name: &str, store: Value| {
        let mut c = json!({"name": name, "kind": "app_installs", "intent": "generic", "daily_budget": 10.0,
            "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
            "ad_groups": [{"name": "app", "theme": "app de vinhos"}]});
        if !store.is_null() {
            c["app_store"] = store;
        }
        c
    };
    let mut p = image_plan_args();
    p["campaigns"][1] = app("Vinellu - App Android", android);
    p["campaigns"]
        .as_array_mut()
        .unwrap()
        .push(app("Vinellu - App iOS", ios));
    p
}

async fn plan_with(input: crate::input::Input, args: Value) -> (SharedWorkspace, ToolOutput) {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", args).await;
    (ws, out)
}

#[tokio::test]
async fn each_app_campaign_lands_on_the_store_page_of_its_own_app() {
    let args = app_plan(json!("google_play"), json!("app_store"));
    let (ws, out) = plan_with(both_apps_input(), args).await;
    assert!(!out.is_error, "{}", out.content);
    let ws = ws.lock().await;
    let c = &ws.account.campaigns;
    assert_eq!(c[1].app_store, Some(crate::input::AppStore::GooglePlay));
    assert_eq!(
        c[1].planned_ad_groups[0].final_url,
        "https://play.google.com/store/apps/details?id=com.vinellu.app"
    );
    assert_eq!(c[2].app_store, Some(crate::input::AppStore::AppStore));
    assert_eq!(
        c[2].planned_ad_groups[0].final_url,
        "https://apps.apple.com/app/id6751919708"
    );
    assert_eq!(c[0].app_store, None, "a search campaign has no app");
}

#[tokio::test]
async fn with_two_apps_a_campaign_without_a_store_is_refused() {
    let args = app_plan(json!("google_play"), Value::Null);
    let (_, out) = plan_with(both_apps_input(), args).await;
    assert!(out.is_error);
    assert!(out.content.to_string().contains("E24"), "{}", out.content);
}

#[tokio::test]
async fn a_live_app_campaign_cannot_change_its_store_e31() {
    let args = app_plan(json!("google_play"), json!("app_store"));
    let (ws, out) = plan_with(both_apps_input(), args.clone()).await;
    assert!(!out.is_error, "{}", out.content);
    {
        // The plan went live: Android on Google Play, iOS on the App Store.
        let mut guard = ws.lock().await;
        let baseline = guard.account.clone();
        guard.live = Some(crate::perf::Live {
            baseline,
            performance: Default::default(),
        });
    }
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let out = t.call("set_account_plan", args).await;
    assert!(!out.is_error, "the same stores are fine: {}", out.content);
    let swapped = app_plan(json!("app_store"), json!("google_play"));
    let out = t.call("set_account_plan", swapped).await;
    assert_eq!(error_codes(&out), ["E31", "E31"], "{}", out.content);
    assert!(
        out.content.to_string().contains("cannot change its app"),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn two_campaigns_for_one_store_are_refused() {
    let args = app_plan(json!("app_store"), json!("app_store"));
    let (_, out) = plan_with(both_apps_input(), args).await;
    assert!(out.content.to_string().contains("E30"), "{}", out.content);
}

#[tokio::test]
async fn with_one_app_the_campaign_takes_its_store_without_naming_it() {
    let mut p = image_plan_args();
    p["campaigns"][1] = json!({"name": "Vinellu - App", "kind": "app_installs", "intent": "generic", "daily_budget": 20.0,
        "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
        "ad_groups": [{"name": "app", "theme": "app de vinhos"}]});
    let (ws, out) = plan_with(app_input(), p).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(
        ws.lock().await.account.campaigns[1].app_store,
        Some(crate::input::AppStore::GooglePlay)
    );
}

#[tokio::test]
async fn with_the_app_available_a_plan_without_an_app_campaign_must_say_why() {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(app_input())));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", image_plan_args()).await;
    assert_eq!(
        error_codes(&out),
        ["NO_APP_REASON"],
        "a PMax that sells the app is not enough"
    );
    assert!(ws.lock().await.account.campaigns.is_empty());
    let mut p = image_plan_args();
    p["campaigns"][0]["rationale"] = json!("No app campaign: the goal is sales on the site.");
    assert!(!t.call("set_account_plan", p).await.is_error);
}

#[tokio::test]
async fn without_a_logo_an_app_run_asks_no_image_reason() {
    let mut input = app_input();
    input.logo = None;
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    assert_eq!(error_codes(&out), ["NO_APP_REASON"]);
    let mut p = plan_args();
    p["campaigns"][0]["rationale"] = json!("No app campaign: the goal is sales on the site.");
    let out = t.call("set_account_plan", p).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn with_a_logo_and_an_app_a_search_only_plan_asks_both_reasons() {
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(app_input())));
    let t = MissionTools::new(ws, MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    assert!(!t.call("set_brand_kit", brand_kit_args()).await.is_error);
    let out = t.call("set_account_plan", plan_args()).await;
    let mut codes = error_codes(&out);
    codes.sort();
    assert_eq!(codes, ["NO_APP_REASON", "NO_IMAGE_REASON"]);
}

#[tokio::test]
async fn required_formats_decide_and_no_reason_is_asked() {
    let mut input = app_input();
    input.formats = vec![crate::google::CampaignKind::Search];
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    t.call("set_brand_kit", brand_kit_args()).await;
    let out = t.call("set_account_plan", plan_args()).await;
    assert!(!out.is_error, "search only, as required: {}", out.content);
}

#[tokio::test]
async fn an_app_campaign_plans_without_conversion_tracking() {
    // The Vinellu run that stopped: tracking off, formats search + demand_gen + app_installs.
    let mut input = app_input();
    input.business.conversion_tracking = false;
    input.formats = vec![
        crate::google::CampaignKind::Search,
        crate::google::CampaignKind::DemandGen,
        crate::google::CampaignKind::AppInstalls,
    ];
    let ws: SharedWorkspace = Arc::new(Mutex::new(Workspace::new(input)));
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    t.call("set_brand_kit", brand_kit_args()).await;
    let plan = json!({"campaigns": [
        {"name": "Busca", "intent": "catalog", "daily_budget": 20.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "r",
         "ad_groups": [{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]},
        {"name": "Feed", "kind": "demand_gen", "intent": "generic", "daily_budget": 15.0, "bid_strategy": {"type": "maximize_clicks"}, "rationale": "r",
         "ad_groups": [{"name": "tintos", "theme": "tintos"}]},
        {"name": "App", "kind": "app_installs", "intent": "generic", "daily_budget": 15.0, "bid_strategy": {"type": "maximize_conversions"}, "rationale": "r",
         "ad_groups": [{"name": "app", "theme": "app"}]}
    ]});
    let out = t.call("set_account_plan", plan).await;
    assert!(!out.is_error, "{}", out.content);
}

// ---- optimize: live account and performance ----

async fn live_planned() -> SharedWorkspace {
    let ws = planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    assert!(
        !t.call("upsert_ad_group", ad_group_args("alamos"))
            .await
            .is_error
    );
    {
        let mut guard = ws.lock().await;
        let baseline = guard.account.clone();
        let files = vec![(
            "k.csv".to_string(),
            crate::perf::read_table(
                "Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Motivos do status,Cliques,Impr.,Custo\n\"\"\"alamos\"\"\",Correspondência de frase,Vinellu - Catalogo,alamos,abaixo do lance de primeira página,9,120,\"9,90\"\n\"\"\"alamos safra\"\"\",Correspondência de frase,Vinellu - Catalogo,alamos,,0,0,\"0,00\"\n"
                    .as_bytes(),
            ),
        )];
        let performance = crate::perf::digest(&files, &baseline);
        guard.live = Some(crate::perf::Live {
            baseline,
            performance,
        });
    }
    ws
}

#[tokio::test]
async fn get_business_shows_the_live_account_and_its_numbers() {
    let ws = live_planned().await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let r = &out.content["result"];
    assert_eq!(
        r["live_account"]["campaigns"][0]["name"],
        "Vinellu - Catalogo"
    );
    assert_eq!(r["live_account"]["campaigns"][0]["ad_groups"][0], "alamos");
    let c = &r["performance"]["campaigns"][0];
    assert_eq!(c["name"], "Vinellu - Catalogo");
    assert_eq!(c["metrics"]["clicks"], 9);
    assert_eq!(c["thin"], true);
    assert!(
        r["performance"]["live_rules"]
            .as_str()
            .unwrap()
            .contains("E27")
    );
    assert!(
        r["performance"]["thin_rule"]
            .as_str()
            .unwrap()
            .contains("structure")
    );
    assert!(
        c.get("ad_groups").is_none(),
        "the plan sees campaign totals only"
    );
}

#[tokio::test]
async fn get_brief_shows_the_live_campaign_and_its_keywords() {
    let ws = live_planned().await;
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("get_brief", json!({}))
        .await;
    let r = &out.content["result"];
    assert_eq!(r["live"]["ad_groups"][0]["name"], "alamos");
    assert_eq!(r["live"]["ad_groups"][0]["default_cpc"], 1.5);
    let g = &r["performance"]["ad_groups"][0];
    assert_eq!(g["keywords"], 2);
    assert_eq!(g["signals"]["below_first_page"], 1);
    assert!(
        r["live_detail"]
            .as_str()
            .unwrap()
            .contains("get_ad_group_performance")
    );

    let brand = campaign_tools(&ws, "vinellu-marca")
        .await
        .call("get_brief", json!({}))
        .await;
    assert!(
        brand.content["result"]["live"].is_null()
            || brand.content["result"]["live"]["ad_groups"]
                .as_array()
                .is_some_and(|a| a.is_empty())
    );
}

#[tokio::test]
async fn without_live_data_the_tools_say_nothing_about_it() {
    let ws = planned().await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(out.content["result"].get("performance").is_none());
    let out = campaign_tools(&ws, "vinellu-catalogo")
        .await
        .call("get_brief", json!({}))
        .await;
    assert!(out.content["result"].get("live").is_none());
}

#[tokio::test]
async fn image_campaign_brief_shows_its_live_asset_groups_and_labels() {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert!(!out.is_error, "{}", out.content);
    {
        let mut guard = ws.lock().await;
        let baseline = guard.account.clone();
        let name = baseline
            .campaigns
            .iter()
            .find(|c| c.slug == "vinellu-pmax")
            .map(|c| c.name.clone())
            .unwrap();
        let csv = format!(
            "Recurso,Tipo de recurso,Campanha,Grupo de anúncios,Classificação de desempenho,Impr.\nTitulo numero 1,Título,{name},tintos,Baixo,90\n"
        );
        let files = vec![("a.csv".to_string(), crate::perf::read_table(csv.as_bytes()))];
        let performance = crate::perf::digest(&files, &baseline);
        guard.live = Some(crate::perf::Live {
            baseline,
            performance,
        });
    }
    // Tools are built per mission attempt, after the workspace has its live data.
    let t = pmax_tools(&ws).await;
    let r = &t.call("get_brief", json!({})).await.content["result"];
    assert_eq!(r["live"]["asset_groups"][0], "tintos");
    let r = &t
        .call("get_ad_group_performance", json!({"ad_group": "tintos"}))
        .await
        .content["result"];
    assert_eq!(r["live"]["name"], "tintos");
    assert_eq!(r["performance"]["assets"][0]["label"], "low");
}

fn tool_names(t: &MissionTools) -> Vec<String> {
    t.specs().into_iter().map(|s| s.name).collect()
}

#[tokio::test]
async fn ad_group_performance_is_a_tool_only_with_live_data() {
    let plain = planned().await;
    let names = tool_names(&campaign_tools(&plain, "vinellu-catalogo").await);
    assert!(!names.contains(&"get_ad_group_performance".to_string()));
    let ws = live_planned().await;
    let names = tool_names(&campaign_tools(&ws, "vinellu-catalogo").await);
    assert!(names.contains(&"get_ad_group_performance".to_string()));
    let names = tool_names(&plan_tools(&ws).await);
    assert!(
        !names.contains(&"get_ad_group_performance".to_string()),
        "campaign missions only"
    );
}

#[tokio::test]
async fn ad_group_performance_returns_one_group_in_detail() {
    let ws = live_planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let before = ws.lock().await.account.clone();
    let out = t
        .call("get_ad_group_performance", json!({"ad_group": "ALAMOS"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    let r = &out.content["result"];
    assert_eq!(r["live"]["default_cpc"], 1.5);
    assert_eq!(
        r["performance"]["keywords"][0]["signals"][0],
        "below_first_page"
    );

    let out = t
        .call("get_ad_group_performance", json!({"ad_group": "luigi"}))
        .await;
    assert_eq!(error_codes(&out), ["NOT_FOUND"]);
    assert!(
        out.content.to_string().contains("alamos"),
        "lists the groups it knows"
    );
    let bad = t
        .call("get_ad_group_performance", json!({"group": "alamos"}))
        .await;
    assert_eq!(error_codes(&bad), ["ARGS"]);
    assert_eq!(ws.lock().await.account, before, "read only");
}

#[tokio::test]
async fn a_group_that_ran_is_rebuilt_only_after_its_detail() {
    let ws = live_planned().await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let before = ws.lock().await.account.clone();
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert_eq!(error_codes(&out), ["LIVE_DETAIL"], "{}", out.content);
    assert!(out.content.to_string().contains("get_ad_group_performance"));
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    let fresh = t.call("upsert_ad_group", ad_group_args("luigi")).await;
    assert!(
        !fresh.is_error,
        "a group that did not run needs no detail: {}",
        fresh.content
    );

    let detail = t
        .call("get_ad_group_performance", json!({"ad_group": "Alamos"}))
        .await;
    assert!(!detail.is_error);
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn an_asset_group_that_ran_is_rebuilt_only_after_its_detail() {
    let ws = image_planned().await;
    assert!(
        !pmax_tools(&ws)
            .await
            .call("upsert_asset_group", asset_group_args())
            .await
            .is_error
    );
    {
        let mut guard = ws.lock().await;
        let baseline = guard.account.clone();
        guard.live = Some(crate::perf::Live {
            baseline,
            performance: Default::default(),
        });
    }
    let t = pmax_tools(&ws).await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert_eq!(error_codes(&out), ["LIVE_DETAIL"], "{}", out.content);
    t.call("get_ad_group_performance", json!({"ad_group": "tintos"}))
        .await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn a_group_with_impressions_is_not_dropped_without_a_reason_e25() {
    let ws = live_planned().await;
    let t = plan_tools(&ws).await;
    let mut renamed = plan_args();
    renamed["campaigns"][0]["ad_groups"][0]["name"] = json!("alamos novo");
    let before = ws.lock().await.account.clone();
    let out = t.call("set_account_plan", renamed.clone()).await;
    assert_eq!(error_codes(&out), ["E25"], "{}", out.content);
    assert!(out.content.to_string().contains("Drop alamos:"));
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    renamed["campaigns"][0]["rationale"] =
        json!("intencao alta\nDrop alamos: misturava dois temas, virou alamos novo");
    let out = t.call("set_account_plan", renamed).await;
    assert!(!out.is_error, "{}", out.content);

    let out = t.call("set_account_plan", plan_args()).await;
    assert!(
        !out.is_error,
        "keeping the name needs no reason: {}",
        out.content
    );
}

#[tokio::test]
async fn a_stalled_or_untracked_campaign_gets_no_more_budget_e27() {
    let ws = live_planned().await;
    let t = plan_tools(&ws).await;
    for flag in ["untracked", "stalled"] {
        {
            let mut guard = ws.lock().await;
            let live = guard.live.as_mut().unwrap();
            let c = &mut live.performance.campaigns[0];
            (c.untracked, c.stalled) = (flag == "untracked", flag == "stalled");
        }
        let mut more = plan_args();
        more["campaigns"][0]["daily_budget"] = json!(40.0);
        more["campaigns"][1]["daily_budget"] = json!(10.0);
        let out = t.call("set_account_plan", more).await;
        assert_eq!(error_codes(&out), ["E27"], "{flag}: {}", out.content);
        assert!(out.content.to_string().contains(flag), "{}", out.content);

        let mut less = plan_args();
        less["campaigns"][0]["daily_budget"] = json!(20.0);
        less["campaigns"][1]["daily_budget"] = json!(30.0);
        let out = t.call("set_account_plan", less).await;
        assert!(!out.is_error, "cutting is always allowed: {}", out.content);
    }
}

async fn spent_on_first_campaign(ws: &SharedWorkspace, cost: f64, conversions: f64) {
    let mut guard = ws.lock().await;
    let c = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
    (c.metrics.cost, c.metrics.conversions) = (cost, conversions);
}

#[tokio::test]
async fn a_campaign_over_its_target_gets_no_more_budget_e27() {
    let ws = live_planned().await;
    spent_on_first_campaign(&ws, 100.0, 2.0).await;
    let mut more = plan_args();
    more["campaigns"][0]["daily_budget"] = json!(40.0);
    more["campaigns"][1]["daily_budget"] = json!(10.0);

    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", more.clone()).await;
    assert!(!out.is_error, "no target, no verdict: {}", out.content);

    ws.lock().await.input.budget.target_cpa = Some(crate::google::Cents(1000));
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", more).await;
    assert_eq!(error_codes(&out), ["E27"], "{}", out.content);
    assert!(
        out.content.to_string().contains("target"),
        "{}",
        out.content
    );

    spent_on_first_campaign(&ws, 10.0, 2.0).await;
    let mut more = plan_args();
    more["campaigns"][0]["daily_budget"] = json!(40.0);
    more["campaigns"][1]["daily_budget"] = json!(10.0);
    let out = plan_tools(&ws).await.call("set_account_plan", more).await;
    assert!(!out.is_error, "within the target may grow: {}", out.content);
}

#[tokio::test]
async fn get_business_gives_the_budget_cap_e27_enforces() {
    let ws = live_planned().await;
    let cap = |out: &ToolOutput| {
        out.content["result"]["performance"]["campaigns"][0]["budget_cap"].clone()
    };
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(cap(&out).is_null(), "nothing limits a healthy campaign");

    {
        let mut guard = ws.lock().await;
        let c = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
        (c.untracked, c.avg_daily_cost) = (true, Some(12.4));
    }
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert_eq!(
        cap(&out),
        13.0,
        "the same 13 that E27 asks in the untracked test"
    );
    let rules = out.content["result"]["performance"]["live_rules"]
        .as_str()
        .unwrap();
    assert!(rules.contains("budget_cap"), "{rules}");
}

#[tokio::test]
async fn get_business_shows_targets_and_the_verdict_of_each_campaign() {
    let ws = live_planned().await;
    spent_on_first_campaign(&ws, 100.0, 0.0).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let r = &out.content["result"];
    assert!(r["budget"]["target_cpa"].is_null() && r["budget"].get("target_cpa").is_some());
    assert!(r["performance"]["campaigns"][0].get("vs_target").is_none());

    ws.lock().await.input.budget.target_cpa = Some(crate::google::Cents(1000));
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let r = &out.content["result"];
    assert_eq!(r["budget"]["target_cpa"], 10.0);
    assert_eq!(r["performance"]["campaigns"][0]["vs_target"], "no_result");
    let rules = r["performance"]["live_rules"].as_str().unwrap();
    assert!(rules.contains("vs_target"), "{rules}");
}

#[tokio::test]
async fn get_business_shows_the_in_app_target_only_when_there_is_one() {
    let ws = live_planned().await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let budget = &out.content["result"]["budget"];
    assert!(budget.get("target_cpa_in_app").is_none());
    ws.lock().await.input.budget.target_cpa_in_app = Some(crate::google::Cents(1250));
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let r = &out.content["result"];
    assert_eq!(r["budget"]["target_cpa_in_app"], 12.5);
    let rules = r["performance"]["live_rules"].as_str().unwrap();
    assert!(rules.contains("target_cpa_in_app"), "{rules}");
}

#[tokio::test]
async fn a_brief_that_ran_unchanged_keeps_its_picture() {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    assert!(
        !t.call("upsert_asset_group", asset_group_args())
            .await
            .is_error
    );
    assert!(!t.call("set_image_briefs", briefs_args()).await.is_error);
    {
        // The run that went live: every brief has its file.
        let mut guard = ws.lock().await;
        let mut baseline = guard.account.clone();
        let pmax = baseline
            .campaigns
            .iter_mut()
            .find(|c| c.slug == "vinellu-pmax")
            .unwrap();
        for b in &mut pmax.asset_groups[0].images {
            b.file = Some(format!("images/vinellu-pmax/tintos-{}.jpg", b.id));
        }
        guard.live = Some(crate::perf::Live {
            baseline,
            performance: Default::default(),
        });
    }
    let t = pmax_tools(&ws).await;
    t.call("get_ad_group_performance", json!({"ad_group": "tintos"}))
        .await;
    let mut changed = briefs_args();
    changed["images"][1]["prompt"] =
        json!("Photo of a different scene, an adult couple at a table");
    let out = t.call("set_image_briefs", changed).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let pmax = guard
        .account
        .campaigns
        .iter()
        .find(|c| c.slug == "vinellu-pmax");
    let images = &pmax.unwrap().asset_groups[0].images;
    assert_eq!(
        images[0].file.as_deref(),
        Some(format!("images/vinellu-pmax/tintos-{}.jpg", images[0].id).as_str()),
        "same id, ratio and prompt reuse the picture"
    );
    assert_eq!(images[1].file, None, "a new prompt is a new picture");
}

#[tokio::test]
async fn an_untracked_campaign_is_capped_at_what_it_spends_e27() {
    let ws = live_planned().await;
    {
        let mut guard = ws.lock().await;
        let c = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
        (c.untracked, c.avg_daily_cost) = (true, Some(12.4));
    }
    let t = plan_tools(&ws).await;
    let mut kept = plan_args();
    kept["campaigns"][0]["daily_budget"] = json!(20.0);
    kept["campaigns"][1]["daily_budget"] = json!(30.0);
    let out = t.call("set_account_plan", kept).await;
    assert_eq!(error_codes(&out), ["E27"], "{}", out.content);
    assert!(out.content.to_string().contains("13"), "{}", out.content);

    let mut cut = plan_args();
    cut["campaigns"][0]["daily_budget"] = json!(13.0);
    cut["campaigns"][1]["daily_budget"] = json!(37.0);
    let out = t.call("set_account_plan", cut).await;
    assert!(!out.is_error, "{}", out.content);
}

async fn live_detail(ws: &SharedWorkspace) -> MissionTools {
    let t = campaign_tools(ws, "vinellu-catalogo").await;
    t.call("get_ad_group_performance", json!({"ad_group": "alamos"}))
        .await;
    t
}

#[tokio::test]
async fn without_the_keyword_reports_the_keywords_that_ran_come_back_w10() {
    let ws = live_planned().await;
    let ran = ws.lock().await.account.campaigns[0].ad_groups[0]
        .keywords
        .clone();
    async fn missing(ws: &SharedWorkspace, kind: crate::perf::ReportKind) {
        ws.lock()
            .await
            .live
            .as_mut()
            .unwrap()
            .performance
            .missing_reports = vec![kind];
    }
    let fewer = || {
        let mut a = ad_group_args("alamos");
        a["keywords"] =
            json!({"variants": ["alamos malbec"], "modifiers": [], "exact_heads": false});
        a
    };
    // The fixture has a keywords report: take it away.
    missing(&ws, crate::perf::ReportKind::Keywords).await;
    let t = live_detail(&ws).await;
    let out = t.call("upsert_ad_group", fewer()).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        warning_codes(&out).contains(&"W10".to_string()),
        "{}",
        out.content
    );
    {
        let guard = ws.lock().await;
        let now = &guard.account.campaigns[0].ad_groups[0].keywords;
        for k in &ran {
            assert!(now.contains(k), "{} came back", k.text);
        }
    }

    // With the keywords report the agent judges, and a drop stays dropped.
    missing(&ws, crate::perf::ReportKind::SearchTerms).await;
    let out = t.call("upsert_ad_group", fewer()).await;
    assert!(
        !warning_codes(&out).contains(&"W10".to_string()),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn an_untracked_campaign_does_not_bid_higher_e28() {
    let ws = live_planned().await;
    ws.lock().await.live.as_mut().unwrap().performance.campaigns[0].untracked = true;
    let t = live_detail(&ws).await;
    let mut higher = ad_group_args("alamos");
    higher["default_cpc"] = json!(2.0);
    let out = t.call("upsert_ad_group", higher).await;
    assert_eq!(error_codes(&out), ["E28"], "{}", out.content);
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(
        !out.is_error,
        "the bid it ran with is fine: {}",
        out.content
    );
}

// ---- ad level optimization ----

fn rated(text: &str, label: crate::perf::AssetLabel, impressions: u64) -> crate::perf::AssetPerf {
    crate::perf::AssetPerf {
        text: text.into(),
        kind: "Headline".into(),
        label,
        label_text: String::new(),
        impressions,
        clicks: 0,
        cost: crate::google::Cents(0),
        conversions: 0.0,
        ctr_pct: None,
        pinned: None,
        status: None,
    }
}

/// The live fixture with rated assets in the `alamos` group. `thin` is the campaign flag.
async fn live_with_assets(thin: bool) -> SharedWorkspace {
    use crate::perf::AssetLabel::{Best, Low};
    let ws = live_planned().await;
    {
        let mut guard = ws.lock().await;
        let p = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
        p.thin = thin;
        let mut best = rated("Compare antes de abrir", Best, 900);
        best.pinned = Some(2);
        p.ad_groups[0].assets = vec![best, rated("Vale a pena provar", Low, 500)];
    }
    ws
}

fn texts_of(out: &ToolOutput, key: &str) -> Vec<String> {
    out.content["result"]["performance"]["ad_groups"][0][key]
        .as_array()
        .map(|a| a.iter().map(|v| v.to_string()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn the_brief_counts_assets_per_group_and_the_rules_tell_the_ad_rule() {
    let ws = live_with_assets(false).await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let out = t.call("get_brief", json!({})).await;
    let g = &out.content["result"]["performance"]["ad_groups"][0];
    assert_eq!(g["ads"]["assets"]["best"], 1, "{g}");
    assert_eq!(g["ads"]["assets"]["low"], 1);
    assert_eq!(g["ads"]["findings"][0]["finding"], "low_assets");
    let rules = out.content["result"]["performance"]["live_rules"]
        .as_str()
        .unwrap();
    assert!(rules.contains("W16") && rules.contains("E40"), "{rules}");
    assert!(
        texts_of(&out, "keywords").is_empty(),
        "the brief stays a summary"
    );
}

#[tokio::test]
async fn a_thin_campaign_gets_no_ad_findings() {
    let ws = live_with_assets(true).await;
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let out = t.call("get_brief", json!({})).await;
    let g = &out.content["result"]["performance"]["ad_groups"][0];
    assert_eq!(g["ads"]["assets"]["low"], 1, "counts stay");
    assert!(g["ads"].get("findings").is_none(), "{g}");
}

#[tokio::test]
async fn the_detail_shows_ads_and_assets_with_their_pins() {
    let ws = live_with_assets(false).await;
    {
        let mut guard = ws.lock().await;
        let ad = crate::perf::AdPerf {
            id: "9".into(),
            ad_strength: crate::perf::AdStrength::Poor,
            ..Default::default()
        };
        guard.live.as_mut().unwrap().performance.campaigns[0].ad_groups[0].ads = vec![ad];
    }
    let t = campaign_tools(&ws, "vinellu-catalogo").await;
    let r = &t
        .call("get_ad_group_performance", json!({"ad_group": "alamos"}))
        .await
        .content["result"];
    assert_eq!(r["performance"]["assets"][0]["pinned"], 2);
    assert_eq!(r["performance"]["ads"][0]["ad_strength"], "poor");
}

#[tokio::test]
async fn dropping_a_best_text_puts_it_back_w16_and_keeps_its_pin() {
    let ws = live_with_assets(false).await;
    {
        // The run's ad pinned the winner to position 2.
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        let rsa = &mut live.baseline.campaigns[0].ad_groups[0].rsa;
        rsa.headline_pins = vec![crate::google::Pin {
            text: "Compare antes de abrir".into(),
            position: 2,
        }];
    }
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Texto novo diferente",
        "Outro novo texto"
    ]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        warning_codes(&out).contains(&"W16".to_string()),
        "{}",
        out.content
    );
    let guard = ws.lock().await;
    let rsa = &guard.account.campaigns[0].ad_groups[0].rsa;
    assert!(rsa.headlines.iter().any(|h| h == "Compare antes de abrir"));
    assert_eq!(rsa.headline_pins.len(), 1);
}

#[tokio::test]
async fn repeating_a_low_text_is_refused_e40_and_changes_nothing() {
    let ws = live_with_assets(false).await;
    let before = ws.lock().await.account.clone();
    let t = live_detail(&ws).await;
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert_eq!(error_codes(&out), ["E40"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn replacing_a_low_text_and_keeping_the_best_is_clean() {
    let ws = live_with_assets(false).await;
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Texto novo diferente",
        "Compare antes de abrir"
    ]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        !warning_codes(&out).contains(&"W16".to_string()),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn a_thin_campaign_may_repeat_a_low_text() {
    let ws = live_with_assets(true).await;
    let t = live_detail(&ws).await;
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert!(error_codes(&out).is_empty(), "{}", out.content);
}

#[tokio::test]
async fn a_text_rated_low_that_converted_is_replaced_not_restored() {
    let ws = live_with_assets(false).await;
    {
        let mut guard = ws.lock().await;
        let p = &mut guard.live.as_mut().unwrap().performance.campaigns[0];
        p.ad_groups[0].assets[1].conversions = 2.0;
    }
    let t = live_detail(&ws).await;
    let out = t.call("upsert_ad_group", ad_group_args("alamos")).await;
    assert_eq!(error_codes(&out), ["E40"], "repeating it is refused");
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Texto novo diferente",
        "Compare antes de abrir"
    ]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        !warning_codes(&out).contains(&"W16".to_string()),
        "the Low text stays out: {}",
        out.content
    );
}

#[tokio::test]
async fn keep_headlines_reads_the_ad_that_ran_on_the_first_upsert_of_a_live_group() {
    let ws = live_with_assets(false).await;
    ws.lock().await.account.campaigns[0].ad_groups.clear();
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Texto novo diferente"
    ]);
    a["rsa"]["keep_headlines"] = json!(["Compare antes de abrir"]);
    let out = t.call("upsert_ad_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let rsa = &guard.account.campaigns[0].ad_groups[0].rsa;
    assert!(rsa.headlines.iter().any(|h| h == "Compare antes de abrir"));
}

#[tokio::test]
async fn a_second_upsert_can_keep_a_text_the_first_one_dropped() {
    let ws = live_with_assets(false).await;
    let t = live_detail(&ws).await;
    let mut first = ad_group_args("alamos");
    first["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec safra",
        "alamos",
        "Texto novo diferente"
    ]);
    let out = t.call("upsert_ad_group", first).await;
    assert!(!out.is_error, "{}", out.content);
    let mut second = ad_group_args("alamos");
    second["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec safra",
        "alamos",
        "Texto novo diferente"
    ]);
    second["rsa"]["keep_headlines"] = json!(["alamos malbec review"]);
    let out = t.call("upsert_ad_group", second).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let rsa = &guard.account.campaigns[0].ad_groups[0].rsa;
    assert!(rsa.headlines.iter().any(|h| h == "alamos malbec review"));
}

#[tokio::test]
async fn keep_headlines_refuses_a_text_neither_ad_has_e39() {
    let ws = live_with_assets(false).await;
    let t = live_detail(&ws).await;
    let mut a = ad_group_args("alamos");
    a["rsa"]["headlines"] = json!([
        "alamos malbec",
        "alamos malbec review",
        "alamos malbec safra",
        "Texto novo diferente"
    ]);
    a["rsa"]["keep_headlines"] = json!(["Texto que nunca existiu"]);
    let out = t.call("upsert_ad_group", a).await;
    assert_eq!(error_codes(&out), ["E39"], "{}", out.content);
}

/// An image campaign with its asset group "tintos" as it ran and these rated headlines.
async fn image_live_with(rows: &[(&str, &str, u32)]) -> SharedWorkspace {
    let ws = image_planned().await;
    let t = pmax_tools(&ws).await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert!(!out.is_error, "{}", out.content);
    let mut guard = ws.lock().await;
    let baseline = guard.account.clone();
    let name = baseline
        .campaigns
        .iter()
        .find(|c| c.slug == "vinellu-pmax")
        .map(|c| c.name.clone())
        .unwrap();
    let mut csv = String::from(
        "Recurso,Tipo de recurso,Campanha,Grupo de anúncios,Classificação de desempenho,Impr.\n",
    );
    for (text, label, impr) in rows {
        csv.push_str(&format!("{text},Título,{name},tintos,{label},{impr}\n"));
    }
    let files = vec![("a.csv".to_string(), crate::perf::read_table(csv.as_bytes()))];
    let performance = crate::perf::digest(&files, &baseline);
    guard.live = Some(crate::perf::Live {
        baseline,
        performance,
    });
    drop(guard);
    ws
}

#[tokio::test]
async fn an_asset_group_may_not_repeat_a_low_text_e40() {
    let ws = image_live_with(&[("Titulo numero 1", "Baixo", 900)]).await;
    // Asset rows alone leave the campaign thin, and thin data moves nothing.
    for c in &mut ws.lock().await.live.as_mut().unwrap().performance.campaigns {
        c.thin = false;
    }
    let before = ws.lock().await.account.clone();
    let t = pmax_tools(&ws).await;
    t.call("get_ad_group_performance", json!({"ad_group": "tintos"}))
        .await;
    let out = t.call("upsert_asset_group", asset_group_args()).await;
    assert_eq!(error_codes(&out), ["E40"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn an_asset_group_gets_back_a_best_text_it_dropped_w16() {
    let ws = image_live_with(&[("Titulo numero 1", "Melhor", 900)]).await;
    let t = pmax_tools(&ws).await;
    t.call("get_ad_group_performance", json!({"ad_group": "tintos"}))
        .await;
    let mut a = asset_group_args();
    a["headlines"] = json!(["Outro titulo 1", "Outro titulo 2", "Outro titulo 3"]);
    let out = t.call("upsert_asset_group", a).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        warning_codes(&out).contains(&"W16".to_string()),
        "{}",
        out.content
    );
    let guard = ws.lock().await;
    let g = &guard.account.campaigns[1].asset_groups[0];
    assert!(g.headlines.iter().any(|h| h == "Titulo numero 1"));
}

/// The live account of `image_live_with`, its reports read as an App campaign's: the column that
/// types a text is `Tipo de campo`, and the campaign is no longer thin.
async fn app_live_with(label: &str, impressions: u32) -> (crate::perf::Live, String) {
    let ws = image_live_with(&[]).await;
    let baseline = ws.lock().await.live.as_ref().unwrap().baseline.clone();
    let name = baseline.campaigns[1].name.clone();
    let csv = format!(
        "Recurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nTitulo numero 1,Título,{name},tintos,{label},{impressions}\n"
    );
    let files = vec![("a.csv".to_string(), crate::perf::read_table(csv.as_bytes()))];
    let mut performance = crate::perf::digest(&files, &baseline);
    for c in &mut performance.campaigns {
        c.thin = false;
    }
    (
        crate::perf::Live {
            baseline,
            performance,
        },
        name,
    )
}

#[tokio::test]
async fn an_app_asset_group_may_not_repeat_a_low_text_e40() {
    let (live, name) = app_live_with("Baixo", 900).await;
    let mut g = live.baseline.campaigns[1].asset_groups[0].clone();
    let issues = super::live::guard_ran_assets(
        &live,
        &name,
        crate::google::CampaignKind::AppInstalls,
        &mut g,
    );
    let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
    assert_eq!(codes, ["E40"], "{issues:?}");
}

#[tokio::test]
async fn an_app_asset_group_gets_back_a_best_text_it_dropped_w16() {
    let (live, name) = app_live_with("Melhor", 900).await;
    let mut g = live.baseline.campaigns[1].asset_groups[0].clone();
    g.headlines = texts("Outro titulo", 5);
    let issues = super::live::guard_ran_assets(
        &live,
        &name,
        crate::google::CampaignKind::AppInstalls,
        &mut g,
    );
    assert!(issues.iter().any(|i| i.code == "W16"), "{issues:?}");
    assert!(g.headlines.iter().any(|h| h == "Titulo numero 1"));
}

/// An App campaign "Vinellu - App" whose group "app" ran with five headlines and one description,
/// "Titulo numero 1" rated Low, and `conversions` in the group report. The campaign is not thin.
async fn app_live_tools(conversions: f64) -> (SharedWorkspace, MissionTools) {
    let mut p = image_plan_args();
    p["campaigns"][1] = json!({"name": "Vinellu - App", "kind": "app_installs", "intent": "generic",
        "daily_budget": 20.0, "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
        "ad_groups": [{"name": "app", "theme": "app de vinhos"}]});
    let (ws, out) = plan_with(app_input(), p).await;
    assert!(!out.is_error, "{}", out.content);
    let kind = || MissionKind::Campaign {
        slug: "vinellu-app".into(),
    };
    let first = MissionTools::new(ws.clone(), kind(), image_settings(), None)
        .await
        .unwrap();
    let out = first
        .call("upsert_asset_group", app_group_args(&texts("Titulo", 5)))
        .await;
    assert!(!out.is_error, "{}", out.content);
    {
        let mut guard = ws.lock().await;
        let baseline = guard.account.clone();
        let table = |csv: String| crate::perf::read_table(csv.as_bytes());
        let conv = format!("{conversions:.2}").replace('.', ",");
        let files = vec![
            ("c.csv".to_string(), table("Status da campanha,Campanha,Orçamento,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - App,\"20,00\",\"40,00\",\"100,00\",\"1.200\",35\n".into())),
            ("g.csv".to_string(), table(format!("Grupo de anúncios,Campanha,Custo,Conversões,Impr.,Cliques\napp,Vinellu - App,\"40,00\",\"{conv}\",\"1.200\",35\n"))),
            ("r.csv".to_string(), table("Recurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nTitulo numero 1,Título,Vinellu - App,app,Baixo,200\n".into())),
        ];
        let mut performance = crate::perf::digest(&files, &baseline);
        for c in &mut performance.campaigns {
            c.thin = false;
        }
        guard.live = Some(crate::perf::Live {
            baseline,
            performance,
        });
    }
    let t = MissionTools::new(ws.clone(), kind(), image_settings(), None)
        .await
        .unwrap();
    t.call("get_ad_group_performance", json!({"ad_group": "app"}))
        .await;
    (ws, t)
}

fn app_group_args(headlines: &[String]) -> Value {
    json!({"name": "app", "headlines": headlines, "descriptions": ["Descubra vinhos no app"]})
}

#[tokio::test]
async fn a_converting_app_group_keeps_its_ad_through_e40_when_nothing_changes() {
    let (ws, t) = app_live_tools(crate::perf::AD_JUDGE_CONVERSIONS + 1.0).await;
    let out = t
        .call("upsert_asset_group", app_group_args(&texts("Titulo", 5)))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(error_codes(&out).is_empty(), "{}", out.content);
    let guard = ws.lock().await;
    assert_eq!(
        guard.account.campaigns[1].asset_groups[0].headlines,
        texts("Titulo", 5)
    );
}

#[tokio::test]
async fn a_converting_app_group_with_a_changed_text_still_gets_e40() {
    let (ws, t) = app_live_tools(crate::perf::AD_JUDGE_CONVERSIONS + 1.0).await;
    let before = ws.lock().await.account.clone();
    let mut heads = texts("Titulo", 5);
    heads[3] = "Outro titulo".into();
    let out = t.call("upsert_asset_group", app_group_args(&heads)).await;
    assert_eq!(error_codes(&out), ["E40"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn an_app_group_below_the_conversion_bar_still_gets_e40_for_a_repeated_low_text() {
    let (ws, t) = app_live_tools(crate::perf::AD_JUDGE_CONVERSIONS - 1.0).await;
    let before = ws.lock().await.account.clone();
    let out = t
        .call("upsert_asset_group", app_group_args(&texts("Titulo", 5)))
        .await;
    assert_eq!(error_codes(&out), ["E40"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn only_an_app_group_that_may_keep_its_ad_gets_the_keep_ad_hint() {
    for (conversions, hinted) in [
        (crate::perf::AD_JUDGE_CONVERSIONS + 1.0, true),
        (crate::perf::AD_JUDGE_CONVERSIONS - 1.0, false),
    ] {
        let (_, t) = app_live_tools(conversions).await;
        let out = t
            .call("get_ad_group_performance", json!({"ad_group": "app"}))
            .await;
        let r = &out.content["result"];
        assert_eq!(r.get("keep_ad").is_some(), hinted, "{r}");
        if hinted {
            assert!(r["keep_ad"].as_str().unwrap().contains("E40"), "{r}");
        }
    }
}

// ---- optimize: account guardrails (E41 to E44) ----

fn acme_ran(name: &str, budget: u64, group: &str, url: &str) -> crate::google::Campaign {
    use crate::google::{AdGroup, BidStrategy, Campaign, CampaignKind, Intent, PlannedAdGroup};
    use crate::money::Cents;
    Campaign {
        name: name.into(),
        slug: crate::input::slugify(name),
        kind: CampaignKind::Search,
        app_store: None,
        intent: Intent::Generic,
        daily_budget: Cents(budget),
        bid_strategy: BidStrategy::ManualCpc,
        rationale: "ran".into(),
        planned_ad_groups: vec![PlannedAdGroup {
            name: group.into(),
            theme: group.into(),
            entity_ids: Vec::new(),
            final_url: url.into(),
        }],
        ad_groups: vec![AdGroup {
            name: group.into(),
            main_keyword: String::new(),
            default_cpc: Cents(100),
            cpc_rationale: "ran".into(),
            final_url: url.into(),
            keywords: Vec::new(),
            negatives: Vec::new(),
            rsa: Default::default(),
        }],
        asset_groups: Vec::new(),
        negatives: Vec::new(),
        assets: None,
    }
}

fn acme_outside(
    name: &str,
    status: crate::perf::LiveStatus,
    budget: f64,
) -> crate::perf::OutsideCampaign {
    crate::perf::OutsideCampaign {
        name: name.into(),
        live_status: Some(status),
        budget: Some(budget),
        metrics: Default::default(),
        cost_share_pct: None,
        spends_blind: false,
    }
}

/// A live account of Acme: 30 on Search and 20 on Brand in the run, 25 on an enabled campaign
/// outside it, and a paused one that spends nothing.
async fn acme_live(guardrails: crate::input::Guardrails) -> SharedWorkspace {
    use crate::perf::{CampaignPerf, Live, LiveStatus, Performance};
    let mut input = testutil::input();
    input.business.name = "Acme".into();
    input.business.url = "https://example.com".into();
    input.business.brand_terms = vec!["acme".into()];
    input.business.pages = ["plans", "pricing"]
        .iter()
        .map(|p| crate::input::Page {
            name: (*p).into(),
            url: format!("https://example.com/{p}"),
        })
        .collect();
    input.catalog.clear();
    input.guardrails = guardrails;
    let mut ws = Workspace::new(input);
    let baseline = crate::google::Account {
        brand_kit: None,
        campaigns: vec![
            acme_ran("Acme - Search", 3000, "plans", "https://example.com/plans"),
            acme_ran("Acme - Brand", 2000, "brand", "https://example.com"),
        ],
    };
    let perf = |name: &str, budget: f64| CampaignPerf {
        name: name.into(),
        live_status: Some(LiveStatus::Enabled),
        budget: Some(budget),
        ..Default::default()
    };
    let performance = Performance {
        campaigns: vec![perf("Acme - Search", 30.0), perf("Acme - Brand", 20.0)],
        outside: vec![
            acme_outside("Acme - Legacy", LiveStatus::Enabled, 25.0),
            acme_outside("Acme - Old", LiveStatus::Paused, 100.0),
        ],
        ..Default::default()
    };
    ws.live = Some(Live {
        baseline,
        performance,
    });
    Arc::new(Mutex::new(ws))
}

fn acme_plan(search: f64, brand: f64) -> Value {
    json!({"campaigns": [
        {"name": "Acme - Search", "intent": "generic", "daily_budget": search,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "keeps what ran",
         "ad_groups": [{"name": "plans", "theme": "acme plans", "entity_ids": []}]},
        {"name": "Acme - Brand", "intent": "brand", "daily_budget": brand,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "protects the brand",
         "ad_groups": [{"name": "brand", "theme": "acme", "entity_ids": []}]}
    ]})
}

fn cap(cents: u64) -> crate::input::Guardrails {
    crate::input::Guardrails {
        max_account_daily: Some(crate::money::Cents(cents)),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_cap_with_no_campaigns_report_read_fails_e41() {
    let ws = acme_live(cap(99_999)).await;
    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .missing_reports = vec![crate::perf::ReportKind::Campaigns];
    let before = ws.lock().await.account.clone();
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
    assert!(
        out.content.to_string().contains("Campaigns report"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .missing_reports = Vec::new();
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(
        !out.is_error,
        "a campaigns report was read: {}",
        out.content
    );

    let ws = acme_live(Default::default()).await;
    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .missing_reports = vec![crate::perf::ReportKind::Campaigns];
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "no cap, no check: {}", out.content);
}

#[tokio::test]
async fn the_account_cap_counts_enabled_campaigns_outside_the_run_e41() {
    // 50 in the run and 25 outside: the paused 100 spends nothing.
    let ws = acme_live(cap(7500)).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "at the cap is accepted: {}", out.content);

    let ws = acme_live(cap(7499)).await;
    let before = ws.lock().await.account.clone();
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
    assert!(out.content.to_string().contains("74.99"), "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
}

#[tokio::test]
async fn a_raise_that_breaks_the_cap_is_refused_even_when_the_campaign_lost_to_budget_e41() {
    let ws = acme_live(cap(7500)).await;
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        live.performance.campaigns[0].lost_to_budget_pct = Some(40.0);
    }
    // Search 30 to 36 (20 percent) and the run to 56: the account would spend 81.
    ws.lock().await.input.budget.daily = crate::money::Cents(5600);
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(36.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
}

#[tokio::test]
async fn outside_campaigns_paused_by_the_import_leave_the_cap_total_e41() {
    let ws = acme_live(cap(5000)).await;
    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .pause_outside_run = vec!["acme - legacy".into()];
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

fn outside_budget(name: &str, cents: u64) -> crate::perf::OutsideBudget {
    crate::perf::OutsideBudget {
        name: name.into(),
        daily: crate::money::Cents(cents),
    }
}

#[tokio::test]
async fn an_outside_campaign_with_a_planned_budget_counts_that_amount_e41() {
    // 50 in the run and 25 outside is 75: over 65. The flag lowers the 25 to 15.
    let ws = acme_live(cap(6500)).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);

    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .outside_budget = vec![outside_budget("acme - legacy", 1500)];
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);

    // A plan one cent over the new total is still refused, and says the room.
    ws.lock().await.input.budget.daily = crate::money::Cents(5001);
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.01, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
    assert!(out.content.to_string().contains("65"), "{}", out.content);
}

#[tokio::test]
async fn a_planned_budget_gives_a_budgetless_outside_campaign_a_count_e41() {
    let ws = acme_live(cap(6500)).await;
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        live.performance.outside[0].budget = None;
        live.performance.outside_budget = vec![outside_budget("Acme - Legacy", 1500)];
    }
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn an_outside_campaign_with_no_budget_fails_the_cap_e41() {
    let ws = acme_live(cap(7500)).await;
    ws.lock().await.live.as_mut().unwrap().performance.outside[0].budget = None;
    let before = ws.lock().await.account.clone();
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
    let text = out.content.to_string();
    assert!(text.contains("Acme - Legacy"), "{text}");
    assert!(text.contains("--pause-outside-run"), "{text}");
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    // No cap, nothing to count: the same plan is accepted.
    let open = acme_live(Default::default()).await;
    open.lock().await.live.as_mut().unwrap().performance.outside[0].budget = None;
    let out = plan_tools(&open)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn a_plan_campaign_named_like_an_outside_one_counts_once_e41() {
    use crate::perf::LiveStatus;
    let ws = acme_live(cap(7500)).await;
    {
        let mut guard = ws.lock().await;
        guard.input.budget.daily = crate::money::Cents(7500);
        let outside = &mut guard.live.as_mut().unwrap().performance.outside;
        outside.push(acme_outside("acme - legacy", LiveStatus::Enabled, 25.0));
    }
    let mut plan = acme_plan(30.0, 20.0);
    plan["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "Acme - Legacy", "intent": "generic", "daily_budget": 25.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "takes over the old campaign",
         "ad_groups": [{"name": "legacy", "theme": "acme legacy", "entity_ids": []}]}
    ));
    let out = plan_tools(&ws).await.call("set_account_plan", plan).await;
    assert!(
        !out.is_error,
        "75 in the plan and nothing outside: {}",
        out.content
    );
}

fn no_raise(names: &[&str]) -> crate::input::Guardrails {
    crate::input::Guardrails {
        no_budget_increase: names.iter().map(|n| (*n).to_string()).collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_listed_campaign_gets_no_budget_raise_e42() {
    let ws = acme_live(no_raise(&["ACME - brand"])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let out = t.call("set_account_plan", acme_plan(25.0, 25.0)).await;
    assert_eq!(error_codes(&out), ["E42"], "{}", out.content);
    assert!(out.content.to_string().contains("20"), "{}", out.content);
    assert_eq!(ws.lock().await.account, before);

    for (search, brand) in [(30.0, 20.0), (35.0, 15.0)] {
        let out = t.call("set_account_plan", acme_plan(search, brand)).await;
        assert!(!out.is_error, "flat or lower: {}", out.content);
    }
}

#[tokio::test]
async fn the_live_budget_is_what_a_listed_campaign_runs_with_e42() {
    let ws = acme_live(no_raise(&["Acme - Brand"])).await;
    // Someone cut it to 18 in Google Ads after the base run exported 20.
    ws.lock().await.live.as_mut().unwrap().performance.campaigns[1].budget = Some(18.0);
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(32.0, 18.0)).await;
    assert!(!out.is_error, "{}", out.content);
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E42"], "{}", out.content);
}

/// `acme_plan` plus `Acme - Legacy`, a campaign the base run never exported and the account
/// only has outside the run.
fn acme_plan_with_legacy(legacy: f64) -> Value {
    let mut plan = acme_plan(30.0, 20.0);
    plan["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "Acme - Legacy", "intent": "generic", "daily_budget": legacy,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "takes over the old campaign",
         "ad_groups": [{"name": "legacy", "theme": "acme legacy", "entity_ids": []}]}
    ));
    plan
}

#[tokio::test]
async fn an_outside_campaign_in_no_budget_increase_gets_no_raise_e42() {
    let ws = acme_live(no_raise(&["ACME - legacy"])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    // The run always sums to budget.daily: 30 and 20 plus the campaign taken over.
    for (legacy, refused) in [(26.0, true), (25.0, false), (20.0, false)] {
        ws.lock().await.input.budget.daily = crate::money::Cents((5000.0 + legacy * 100.0) as u64);
        let out = t
            .call("set_account_plan", acme_plan_with_legacy(legacy))
            .await;
        if refused {
            assert_eq!(error_codes(&out), ["E42"], "{}", out.content);
            assert!(out.content.to_string().contains("25"), "{}", out.content);
            assert_eq!(ws.lock().await.account, before);
        } else {
            assert!(!out.is_error, "flat or lower: {}", out.content);
        }
    }
}

#[tokio::test]
async fn an_outside_campaign_with_no_known_budget_is_not_checked_e42() {
    let ws = acme_live(no_raise(&["Acme - Legacy"])).await;
    {
        let mut guard = ws.lock().await;
        guard.input.budget.daily = crate::money::Cents(7600);
        guard.live.as_mut().unwrap().performance.outside[0].budget = None;
    }
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan_with_legacy(26.0))
        .await;
    assert!(!out.is_error, "no number is made up: {}", out.content);
}

fn lock(names: &[&str]) -> crate::input::Guardrails {
    crate::input::Guardrails {
        lock_budget: names.iter().map(|n| (*n).to_string()).collect(),
        ..Default::default()
    }
}

/// The table form of `lock_budget`: each campaign is held at the given cents.
fn lock_at(pairs: &[(&str, u64)]) -> crate::input::Guardrails {
    crate::input::Guardrails {
        lock_budget_at: pairs
            .iter()
            .map(|(n, c)| ((*n).to_string(), crate::money::Cents(*c)))
            .collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_locked_budget_is_not_raised_or_cut_e44() {
    let ws = acme_live(lock(&["ACME - brand"])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    for (search, brand) in [(25.0, 25.0), (35.0, 15.0)] {
        let out = t.call("set_account_plan", acme_plan(search, brand)).await;
        assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
        let text = out.content.to_string();
        assert!(text.contains("Acme - Brand"), "{text}");
        assert!(text.contains("lock_budget"), "{text}");
        assert!(text.contains("20"), "{text}");
        assert!(text.contains("campaigns[1].daily_budget"), "{text}");
        assert_eq!(
            ws.lock().await.account,
            before,
            "a refused call changes nothing"
        );
    }

    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "flat is accepted: {}", out.content);
}

#[tokio::test]
async fn the_live_budget_is_what_a_locked_campaign_runs_with_e44() {
    let ws = acme_live(lock(&["Acme - Brand"])).await;
    // Someone cut it to 18 in Google Ads after the base run exported 20.
    ws.lock().await.live.as_mut().unwrap().performance.campaigns[1].budget = Some(18.0);
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(32.0, 18.0)).await;
    assert!(!out.is_error, "{}", out.content);
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
}

/// `normalize` is not idempotent for J + combining caron, so a lock on such a name must be
/// compared against a name normalized exactly once.
fn acme_plan_named(search: f64, brand: f64, brand_name: &str) -> Value {
    let mut plan = acme_plan(search, brand);
    plan["campaigns"][1]["name"] = json!(brand_name);
    plan
}

#[tokio::test]
async fn a_table_lock_on_a_name_with_a_combining_mark_holds_e44() {
    let name = "Acme J\u{030c} - Brand";
    let ws = acme_live(lock_at(&[(name, 2000)])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let out = t
        .call("set_account_plan", acme_plan_named(32.0, 18.0, name))
        .await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t
        .call("set_account_plan", acme_plan_named(30.0, 20.0, name))
        .await;
    assert!(
        !out.is_error,
        "the locked value is accepted: {}",
        out.content
    );
}

#[tokio::test]
async fn a_list_lock_on_a_name_with_a_combining_mark_holds_e44() {
    let name = "Acme J\u{030c} - Brand";
    let ws = acme_live(lock(&[name])).await;
    {
        let mut guard = ws.lock().await;
        let campaign = &mut guard.live.as_mut().unwrap().performance.campaigns[1];
        campaign.name = name.into();
        campaign.budget = Some(20.0);
    }
    let t = plan_tools(&ws).await;
    let out = t
        .call("set_account_plan", acme_plan_named(32.0, 18.0, name))
        .await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
    let out = t
        .call("set_account_plan", acme_plan_named(30.0, 20.0, name))
        .await;
    assert!(!out.is_error, "flat is accepted: {}", out.content);
}

#[tokio::test]
async fn an_outside_campaign_the_plan_names_is_locked_e44() {
    let ws = acme_live(lock(&["acme - LEGACY"])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    // The run always sums to budget.daily: 30 and 20 plus the campaign taken over.
    for (legacy, refused) in [(26.0, true), (24.0, true), (25.0, false)] {
        ws.lock().await.input.budget.daily = crate::money::Cents((5000.0 + legacy * 100.0) as u64);
        let out = t
            .call("set_account_plan", acme_plan_with_legacy(legacy))
            .await;
        if refused {
            assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
            assert!(out.content.to_string().contains("25"), "{}", out.content);
            assert_eq!(ws.lock().await.account, before);
        } else {
            assert!(!out.is_error, "flat is accepted: {}", out.content);
        }
    }
}

#[tokio::test]
async fn an_unknown_budget_is_not_locked_e44() {
    let ws = acme_live(lock(&["Acme - Legacy"])).await;
    {
        let mut guard = ws.lock().await;
        guard.input.budget.daily = crate::money::Cents(7600);
        guard.live.as_mut().unwrap().performance.outside[0].budget = None;
    }
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan_with_legacy(26.0))
        .await;
    assert!(!out.is_error, "no number is made up: {}", out.content);
}

#[tokio::test]
async fn a_campaign_in_both_lists_gets_one_e44() {
    let ws = acme_live(crate::input::Guardrails {
        no_budget_increase: vec!["Acme - Brand".into()],
        lock_budget: vec!["Acme - Brand".into()],
        ..Default::default()
    })
    .await;
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(25.0, 25.0)).await;
    assert_eq!(error_codes(&out), ["E44"], "the lock wins: {}", out.content);
    let out = t.call("set_account_plan", acme_plan(35.0, 15.0)).await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn the_cap_counts_a_locked_campaign_e41() {
    let mut g = lock(&["Acme - Brand"]);
    g.max_account_daily = Some(crate::money::Cents(7499));
    let ws = acme_live(g).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E41"], "{}", out.content);
}

#[tokio::test]
async fn a_locked_campaign_skips_e27() {
    let untracked = |ws: &SharedWorkspace| {
        let ws = ws.clone();
        async move {
            let mut guard = ws.lock().await;
            let brand = &mut guard.live.as_mut().unwrap().performance.campaigns[1];
            brand.untracked = true;
            brand.avg_daily_cost = Some(5.0);
        }
    };
    let ws = acme_live(Default::default()).await;
    untracked(&ws).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E27"], "{}", out.content);

    let ws = acme_live(lock(&["Acme - Brand"])).await;
    untracked(&ws).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "the lock wins over E27: {}", out.content);
}

#[tokio::test]
async fn get_business_hides_the_budget_cap_of_a_locked_campaign() {
    let brand_view = |ws: SharedWorkspace| async move {
        {
            let mut guard = ws.lock().await;
            let brand = &mut guard.live.as_mut().unwrap().performance.campaigns[1];
            brand.untracked = true;
            brand.avg_daily_cost = Some(5.0);
        }
        let out = plan_tools(&ws).await.call("get_business", json!({})).await;
        out.content["result"].clone()
    };
    let r = brand_view(acme_live(Default::default()).await).await;
    assert_eq!(r["performance"]["campaigns"][1]["budget_cap"], 5.0);
    let rules = r["performance"]["live_rules"].as_str().unwrap();
    assert!(rules.contains("budget_cap"), "{rules}");

    let r = brand_view(acme_live(lock(&["Acme - Brand"])).await).await;
    assert!(
        r["performance"]["campaigns"][1]["budget_cap"].is_null(),
        "the lock wins over the cap: {r}"
    );
    assert_eq!(r["guardrails"]["lock_budget"][0]["daily_budget"], 20.0);
    let rules = r["performance"]["live_rules"].as_str().unwrap();
    assert!(!rules.contains("budget_cap"), "{rules}");
}

// A lock holds only where E44 can check it, that is, where the current budget is known. The
// campaigns report, the outside list and the base run all feed that number, and the cap needs the
// base run too, so no plan can give a capped campaign an unknown budget: the shared predicate is
// tested directly. The view and E27 both ask it, so they cannot disagree.
#[tokio::test]
async fn a_lock_with_no_known_budget_keeps_the_e27_fallback() {
    let ws = acme_live(lock(&["Acme - Brand", "Acme - Nowhere"])).await;
    let guard = ws.lock().await;
    let live = guard.live.as_ref().unwrap();
    let g = &guard.input.guardrails;
    let holds = |name: &str| super::guardrails::holds_budget(live, g, name);
    assert!(holds("Acme - Brand"), "locked, budget known");
    assert!(!holds("Acme - Nowhere"), "locked, no source knows it");
    assert!(!holds("Acme - Search"), "known but not locked");
}

#[tokio::test]
async fn a_campaign_is_held_at_a_value_below_the_live_budget_e44() {
    let ws = acme_live(lock_at(&[("ACME - brand", 1500)])).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    for (search, brand) in [(30.0, 20.0), (32.0, 18.0)] {
        let out = t.call("set_account_plan", acme_plan(search, brand)).await;
        assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
        let text = out.content.to_string();
        assert!(text.contains("lock_budget"), "{text}");
        assert!(text.contains("15"), "the value it is held at: {text}");
        assert!(text.contains("campaigns[1].daily_budget"), "{text}");
        assert_eq!(
            ws.lock().await.account,
            before,
            "a refused call changes nothing"
        );
    }
    let out = t.call("set_account_plan", acme_plan(35.0, 15.0)).await;
    assert!(
        !out.is_error,
        "the locked value is accepted: {}",
        out.content
    );
}

#[tokio::test]
async fn a_campaign_is_held_at_a_value_above_the_live_budget_e44() {
    let ws = acme_live(lock_at(&[("Acme - Brand", 2500)])).await;
    let t = plan_tools(&ws).await;
    for (search, brand) in [(30.0, 20.0), (28.0, 22.0)] {
        let out = t.call("set_account_plan", acme_plan(search, brand)).await;
        assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
        assert!(out.content.to_string().contains("25"), "{}", out.content);
    }
    let out = t.call("set_account_plan", acme_plan(25.0, 25.0)).await;
    assert!(
        !out.is_error,
        "the locked value is accepted: {}",
        out.content
    );
}

#[tokio::test]
async fn a_campaign_in_both_lists_with_a_value_gets_one_e44() {
    let mut g = lock_at(&[("Acme - Brand", 2500)]);
    g.no_budget_increase = vec!["Acme - Brand".into()];
    let ws = acme_live(g).await;
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
    let out = t.call("set_account_plan", acme_plan(25.0, 25.0)).await;
    assert!(!out.is_error, "the lock wins over E42: {}", out.content);
}

#[tokio::test]
async fn a_value_lock_holds_with_no_known_budget_and_skips_e27() {
    let ws = acme_live(lock_at(&[("Acme - Nowhere", 1000)])).await;
    {
        let guard = ws.lock().await;
        let live = guard.live.as_ref().unwrap();
        let g = &guard.input.guardrails;
        assert!(super::guardrails::holds_budget(live, g, "Acme - Nowhere"));
        assert!(!super::guardrails::holds_budget(live, g, "Acme - Brand"));
    }
    // Brand is capped at 5 by E27 unless a lock holds it, even with no budget the report knows.
    let ws = acme_live(lock_at(&[("Acme - Brand", 2500)])).await;
    {
        let mut guard = ws.lock().await;
        let brand = &mut guard.live.as_mut().unwrap().performance.campaigns[1];
        brand.untracked = true;
        brand.avg_daily_cost = Some(5.0);
        let live = guard.live.as_ref().unwrap();
        let (b, g) = (&guard.input.budget, &guard.input.guardrails);
        assert!(super::live::enforced_cap(live, b, g, "Acme - Brand").is_none());
    }
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(25.0, 25.0))
        .await;
    assert!(
        !out.is_error,
        "the value lock wins over E27: {}",
        out.content
    );
}

#[tokio::test]
async fn a_value_lock_with_no_live_budget_is_still_checked_e44() {
    // The campaign is in no report and no base run: the value is the only number there is.
    let ws = acme_live(lock_at(&[("Acme - Legacy", 3000)])).await;
    {
        let mut guard = ws.lock().await;
        guard.live.as_mut().unwrap().performance.outside[0].budget = None;
    }
    let t = plan_tools(&ws).await;
    // The run always sums to budget.daily: 30 and 20 plus the campaign taken over.
    ws.lock().await.input.budget.daily = crate::money::Cents(7600);
    let out = t
        .call("set_account_plan", acme_plan_with_legacy(26.0))
        .await;
    assert_eq!(error_codes(&out), ["E44"], "{}", out.content);
    let text = out.content.to_string();
    assert!(text.contains("30"), "{text}");
    assert!(
        !text.contains("it runs with"),
        "no live budget to name: {text}"
    );
    ws.lock().await.input.budget.daily = crate::money::Cents(8000);
    let out = t
        .call("set_account_plan", acme_plan_with_legacy(30.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn get_business_shows_the_locked_value_next_to_the_live_budget() {
    let ws = acme_live(lock_at(&[("Acme - Brand", 1500)])).await;
    {
        let mut guard = ws.lock().await;
        let brand = &mut guard.live.as_mut().unwrap().performance.campaigns[1];
        brand.untracked = true;
        brand.avg_daily_cost = Some(5.0);
    }
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let r = &out.content["result"];
    let entry = &r["guardrails"]["lock_budget"][0];
    assert_eq!(entry["name"], "Acme - Brand");
    assert_eq!(entry["locked_budget"], 15.0);
    assert_eq!(entry["daily_budget"], 20.0);
    assert!(
        r["performance"]["campaigns"][1]["budget_cap"].is_null(),
        "{r}"
    );

    let ws = acme_live(lock(&["Acme - Brand"])).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let entry = &out.content["result"]["guardrails"]["lock_budget"][0];
    assert!(
        entry.get("locked_budget").is_none(),
        "the list form has none: {entry}"
    );
}

fn lock_urls() -> crate::input::Guardrails {
    crate::input::Guardrails {
        lock_final_urls: true,
        ..Default::default()
    }
}

fn with_url(mut plan: Value, url: &str) -> Value {
    plan["campaigns"][0]["ad_groups"][0]["final_url"] = json!(url);
    plan
}

async fn first_group_url(ws: &SharedWorkspace) -> String {
    let guard = ws.lock().await;
    guard.account.campaigns[0].planned_ad_groups[0]
        .final_url
        .clone()
}

#[tokio::test]
async fn a_locked_final_url_stays_as_the_group_ran_with_it_e43() {
    let ws = acme_live(lock_urls()).await;
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/plans");

    let same = with_url(acme_plan(30.0, 20.0), "https://example.com/plans/");
    let out = t.call("set_account_plan", same).await;
    assert!(!out.is_error, "the same page: {}", out.content);
    assert_eq!(
        first_group_url(&ws).await,
        "https://example.com/plans",
        "the text it ran with, not the spelling the plan wrote"
    );
}

#[tokio::test]
async fn a_plan_that_changes_a_locked_final_url_is_refused_e43() {
    let ws = acme_live(lock_urls()).await;
    let t = plan_tools(&ws).await;
    t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    let before = ws.lock().await.account.clone();
    // Another page of the same site, allowed everywhere else.
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/pricing");
    let out = t.call("set_account_plan", moved.clone()).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert!(
        out.content
            .to_string()
            .contains("https://example.com/plans"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    let open = acme_live(Default::default()).await;
    let out = plan_tools(&open)
        .await
        .call("set_account_plan", moved)
        .await;
    assert!(
        !out.is_error,
        "without the lock the page may change: {}",
        out.content
    );
}

fn lock_urls_allowing(pages: &[&str]) -> crate::input::Guardrails {
    crate::input::Guardrails {
        final_url_allow: pages.iter().map(|p| p.to_string()).collect(),
        ..lock_urls()
    }
}

#[tokio::test]
async fn a_locked_group_may_move_to_a_page_in_final_url_allow() {
    let ws = acme_live(lock_urls_allowing(&["https://example.com/pricing"])).await;
    let t = plan_tools(&ws).await;
    // The trailing slash makes no difference, and the plan stores the entry as written.
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/pricing/");
    let out = t.call("set_account_plan", moved).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/pricing");
}

#[tokio::test]
async fn a_page_outside_final_url_allow_is_still_e43_with_a_hint() {
    let ws = acme_live(lock_urls_allowing(&["https://example.com/pricing"])).await;
    let t = plan_tools(&ws).await;
    t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    let before = ws.lock().await.account.clone();
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/");
    let out = t.call("set_account_plan", moved).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    let text = out.content.to_string();
    assert!(text.contains("runs on https://example.com/plans"), "{text}");
    assert!(text.contains("final_url_allow"), "{text}");
    assert!(text.contains("https://example.com/pricing"), "{text}");
    assert_eq!(ws.lock().await.account, before);

    let ws = acme_live(lock_urls()).await;
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/pricing");
    let out = plan_tools(&ws).await.call("set_account_plan", moved).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert!(
        !out.content.to_string().contains("final_url_allow"),
        "no hint when nothing is listed: {}",
        out.content
    );
}

#[tokio::test]
async fn a_listed_page_still_has_to_pass_e07() {
    let ws = acme_live(lock_urls_allowing(&["https://example.com/app"])).await;
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/app");
    let out = plan_tools(&ws).await.call("set_account_plan", moved).await;
    assert_eq!(error_codes(&out), ["E07"], "{}", out.content);
}

#[tokio::test]
async fn final_url_allow_does_nothing_without_the_lock() {
    let guardrails = crate::input::Guardrails {
        lock_final_urls: false,
        ..lock_urls_allowing(&["https://example.com/pricing"])
    };
    let ws = acme_live(guardrails).await;
    let moved = with_url(acme_plan(30.0, 20.0), "https://example.com/");
    let out = plan_tools(&ws).await.call("set_account_plan", moved).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/");
}

fn acme_rsa_args() -> Value {
    json!({
        "name": "plans", "default_cpc": 1.5, "cpc_rationale": "what it ran with",
        "keywords": {"variants": ["acme plans"], "modifiers": ["pricing"], "exact_heads": true},
        "negatives": [{"text": "jobs", "match": "phrase"}],
        "rsa": {"headlines": ["acme plans", "acme plans online", "acme plans pricing", "Compare before you buy", "Start in minutes"],
                "descriptions": ["See every plan and pick the right one"], "path1": "plans", "path2": ""}
    })
}

/// The ad the Search mission builds for `plans` after the plan kept (or did not keep) its URL.
async fn acme_built_url(guardrails: crate::input::Guardrails) -> String {
    let ws = acme_live(guardrails).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
    let t = campaign_tools(&ws, "acme-search").await;
    t.call("get_ad_group_performance", json!({"ad_group": "plans"}))
        .await;
    let out = t.call("upsert_ad_group", acme_rsa_args()).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    guard.account.campaigns[0].ad_groups[0].final_url.clone()
}

#[tokio::test]
async fn a_locked_final_url_survives_upsert_ad_group_e43() {
    assert_eq!(
        acme_built_url(lock_urls()).await,
        "https://example.com/plans",
        "the replacement ad keeps the page the group ran with"
    );
    assert_eq!(
        acme_built_url(Default::default()).await,
        "https://example.com",
        "without the lock the plan picks the page"
    );
}

/// Acme's live account with its Search campaign turned into a Demand Gen one whose asset group
/// `plans` ran on `/plans`.
async fn acme_demand_gen_live() -> SharedWorkspace {
    use crate::google::{AssetGroup, BidStrategy, CampaignKind};
    let ws = acme_live(lock_urls()).await;
    {
        let mut guard = ws.lock().await;
        guard.input.logo = Some("/tmp/logo.png".into());
        guard.input.business.conversion_tracking = true;
        let ran = &mut guard.live.as_mut().unwrap().baseline.campaigns[0];
        ran.kind = CampaignKind::DemandGen;
        ran.bid_strategy = BidStrategy::MaximizeClicks { max_cpc: None };
        ran.ad_groups.clear();
        ran.asset_groups = vec![AssetGroup {
            name: "plans".into(),
            final_url: "https://example.com/plans".into(),
            business_name: "Acme".into(),
            headlines: texts("Old title", 5),
            long_headlines: Vec::new(),
            descriptions: vec!["Every Acme plan in one page".into()],
            search_themes: Vec::new(),
            images: Vec::new(),
        }];
    }
    ws
}

fn demand_gen_plan() -> Value {
    let mut plan = acme_plan(30.0, 20.0);
    plan["campaigns"][0]["kind"] = json!("demand_gen");
    plan["campaigns"][0]["bid_strategy"] = json!({"type": "maximize_clicks"});
    plan
}

#[tokio::test]
async fn a_locked_final_url_holds_for_a_demand_gen_asset_group_e43() {
    let ws = acme_demand_gen_live().await;
    let plan_t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let before = ws.lock().await.account.clone();
    let moved = with_url(demand_gen_plan(), "https://example.com/pricing");
    let out = plan_t.call("set_account_plan", moved).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused plan changes nothing"
    );

    let out = plan_t.call("set_account_plan", demand_gen_plan()).await;
    assert!(!out.is_error, "{}", out.content);
    let kind = MissionKind::Campaign {
        slug: "acme-search".into(),
    };
    let t = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    t.call("get_ad_group_performance", json!({"ad_group": "plans"}))
        .await;
    let args = json!({"name": "plans", "business_name": "Acme",
        "headlines": texts("New title", 5),
        "long_headlines": [],
        "descriptions": ["Every Acme plan in one page", "Compare plans and start today"],
        "search_themes": []});
    let out = t.call("upsert_asset_group", args).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let group = &guard.account.campaigns[0].asset_groups[0];
    assert_eq!(group.final_url, "https://example.com/plans");
}

#[tokio::test]
async fn a_demand_gen_asset_group_moves_to_an_allowed_page() {
    let ws = acme_demand_gen_live().await;
    ws.lock().await.input.guardrails = lock_urls_allowing(&["https://example.com/pricing"]);
    let plan_t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let moved = with_url(demand_gen_plan(), "https://example.com/pricing");
    let out = plan_t.call("set_account_plan", moved).await;
    assert!(!out.is_error, "{}", out.content);
    let kind = MissionKind::Campaign {
        slug: "acme-search".into(),
    };
    let t = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    t.call("get_ad_group_performance", json!({"ad_group": "plans"}))
        .await;
    let args = json!({"name": "plans", "business_name": "Acme",
        "headlines": texts("New title", 5),
        "long_headlines": [],
        "descriptions": ["Every Acme plan in one page", "Compare plans and start today"],
        "search_themes": []});
    let out = t.call("upsert_asset_group", args).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let group = &guard.account.campaigns[0].asset_groups[0];
    assert_eq!(group.final_url, "https://example.com/pricing");
}

#[tokio::test]
async fn a_group_that_never_ran_is_free_to_pick_its_page_with_the_lock_on() {
    let ws = acme_live(lock_urls()).await;
    let mut plan = acme_plan(30.0, 20.0);
    plan["campaigns"][0]["ad_groups"][0]["name"] = json!("pricing");
    let out = plan_tools(&ws)
        .await
        .call(
            "set_account_plan",
            with_url(plan, "https://example.com/pricing"),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
}

/// An ad of the Ads report in `group` of campaign `campaign` (index in the campaigns report).
async fn live_ad(
    ws: &SharedWorkspace,
    campaign: usize,
    group: &str,
    url: &str,
    status: crate::perf::LiveStatus,
) {
    use crate::perf::{AdGroupPerf, AdPerf, Metrics};
    let mut guard = ws.lock().await;
    let groups = &mut guard.live.as_mut().unwrap().performance.campaigns[campaign].ad_groups;
    let ad = AdPerf {
        status: Some(status),
        final_url: url.into(),
        metrics: Metrics {
            impressions: 10,
            ..Default::default()
        },
        ..Default::default()
    };
    match groups.iter_mut().find(|g| g.name == group) {
        Some(g) => g.ads.push(ad),
        None => groups.push(AdGroupPerf {
            name: group.into(),
            ads: vec![ad],
            ..Default::default()
        }),
    }
}

#[tokio::test]
async fn the_lock_follows_the_url_the_ads_run_with_now_e43() {
    use crate::perf::LiveStatus::{Enabled, Paused};
    let ws = acme_live(lock_urls()).await;
    live_ad(&ws, 0, "plans", "https://example.com/pricing", Enabled).await;
    live_ad(&ws, 0, "plans", "https://example.com/plans", Paused).await;
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/pricing");

    let same = with_url(acme_plan(30.0, 20.0), "https://example.com/pricing");
    let out = t.call("set_account_plan", same).await;
    assert!(!out.is_error, "the live page: {}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/pricing");

    let before = ws.lock().await.account.clone();
    let old = with_url(acme_plan(30.0, 20.0), "https://example.com/plans");
    let out = t.call("set_account_plan", old).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert!(
        out.content.to_string().contains("/pricing"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
}

#[tokio::test]
async fn a_group_only_the_report_has_is_locked_to_its_live_url_e43() {
    use crate::perf::LiveStatus::Enabled;
    let ws = acme_live(lock_urls()).await;
    live_ad(&ws, 0, "offers", "https://example.com/pricing", Enabled).await;
    let mut plan = acme_plan(30.0, 20.0);
    plan["campaigns"][0]["ad_groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "offers", "theme": "acme offers", "entity_ids": []}));
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", plan.clone()).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(
        ws.lock().await.account.campaigns[0].planned_ad_groups[1].final_url,
        "https://example.com/pricing"
    );

    plan["campaigns"][0]["ad_groups"][1]["final_url"] = json!("https://example.com");
    let out = t.call("set_account_plan", plan).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
}

#[tokio::test]
async fn a_demand_gen_asset_group_is_locked_to_its_live_url_e43() {
    use crate::perf::LiveStatus::Enabled;
    let ws = acme_demand_gen_live().await;
    live_ad(&ws, 0, "plans", "https://example.com/pricing", Enabled).await;
    let t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let out = t.call("set_account_plan", demand_gen_plan()).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/pricing");

    let before = ws.lock().await.account.clone();
    let old = with_url(demand_gen_plan(), "https://example.com/plans");
    let out = t.call("set_account_plan", old).await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);
}

#[tokio::test]
async fn get_business_lists_the_pages_a_locked_group_may_move_to() {
    let guardrails = lock_urls_allowing(&["https://example.com/pricing"]);
    let ws = acme_live(guardrails.clone()).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let g = &out.content["result"]["guardrails"];
    assert_eq!(g["final_url_allow"], json!(["https://example.com/pricing"]));

    let no_list = acme_live(lock_urls()).await;
    let out = plan_tools(&no_list)
        .await
        .call("get_business", json!({}))
        .await;
    assert!(
        out.content["result"]["guardrails"]
            .get("final_url_allow")
            .is_none()
    );

    // Without the lock the list has no effect, so the plan is not told about it.
    let off = crate::input::Guardrails {
        lock_final_urls: false,
        ..guardrails
    };
    let ws = acme_live(off).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    assert!(
        out.content["result"]["guardrails"]
            .get("final_url_allow")
            .is_none()
    );
}

#[tokio::test]
async fn get_business_counts_the_planned_outside_budget() {
    let ws = acme_live(cap(7500)).await;
    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .outside_budget = vec![outside_budget("Acme - Legacy", 1500)];
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let g = &out.content["result"]["guardrails"];
    assert_eq!(g["outside_daily"], 15.0, "{g}");
    assert_eq!(g["room_for_the_run"], 60.0, "{g}");
}

#[tokio::test]
async fn get_business_gives_the_room_the_guardrails_leave_the_run() {
    let ws = acme_live(crate::input::Guardrails {
        max_account_daily: Some(crate::money::Cents(7500)),
        no_budget_increase: vec!["Acme - Brand".into()],
        lock_budget: vec!["Acme - Search".into()],
        lock_final_urls: true,
        rewrite_only_on_findings: true,
        ..Default::default()
    })
    .await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let g = &out.content["result"]["guardrails"];
    assert_eq!(g["max_account_daily"], 75.0, "{g}");
    assert_eq!(
        g["outside_daily"], 25.0,
        "the paused campaign spends nothing"
    );
    assert_eq!(g["room_for_the_run"], 50.0);
    assert_eq!(g["no_budget_increase"][0]["name"], "Acme - Brand");
    assert_eq!(g["no_budget_increase"][0]["daily_budget"], 20.0);
    assert_eq!(g["lock_budget"][0]["name"], "Acme - Search");
    assert_eq!(g["lock_budget"][0]["daily_budget"], 30.0);
    assert_eq!(g["lock_final_urls"], true);
    assert_eq!(g["rewrite_only_on_findings"], true);
    assert!(g["rule"].as_str().unwrap().contains("E44"), "{g}");

    let plain = acme_live(Default::default()).await;
    let out = plan_tools(&plain)
        .await
        .call("get_business", json!({}))
        .await;
    assert!(out.content["result"].get("guardrails").is_none());

    let locked = acme_live(crate::input::Guardrails {
        lock_final_urls: true,
        ..Default::default()
    })
    .await;
    let out = plan_tools(&locked)
        .await
        .call("get_business", json!({}))
        .await;
    assert_eq!(out.content["result"]["guardrails"]["lock_final_urls"], true);
    assert!(
        !out.content.to_string().contains("rewrite_only_on_findings"),
        "{}",
        out.content
    );
}

/// The Ads rows of `Acme - Legacy`, a campaign outside the run, and a budget that sums with it.
async fn acme_legacy_running_on(ws: &SharedWorkspace, url: &str) {
    use crate::perf::{AdGroupPerf, AdPerf, CampaignPerf, LiveStatus, Metrics};
    let mut guard = ws.lock().await;
    guard.input.budget.daily = crate::money::Cents(7500);
    guard.live.as_mut().unwrap().performance.outside_ads = vec![CampaignPerf {
        name: "Acme - Legacy".into(),
        ad_groups: vec![AdGroupPerf {
            name: "legacy".into(),
            ads: vec![AdPerf {
                status: Some(LiveStatus::Enabled),
                final_url: url.into(),
                metrics: Metrics {
                    impressions: 10,
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
}

fn legacy_on(url: &str) -> Value {
    let mut plan = acme_plan_with_legacy(25.0);
    plan["campaigns"][2]["ad_groups"][0]["final_url"] = json!(url);
    plan
}

#[tokio::test]
async fn a_takeover_of_an_outside_campaign_keeps_the_url_it_runs_with_e43() {
    let ws = acme_live(lock_urls()).await;
    acme_legacy_running_on(&ws, "https://example.com/pricing").await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let out = t
        .call("set_account_plan", legacy_on("https://example.com/plans"))
        .await;
    assert_eq!(error_codes(&out), ["E43"], "{}", out.content);
    assert!(
        out.content
            .to_string()
            .contains("https://example.com/pricing"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    let out = t.call("set_account_plan", legacy_on("")).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let legacy = &guard.account.campaigns[2].planned_ad_groups[0];
    assert_eq!(legacy.final_url, "https://example.com/pricing");
}

#[tokio::test]
async fn a_takeover_may_change_its_url_without_the_lock() {
    let ws = acme_live(Default::default()).await;
    acme_legacy_running_on(&ws, "https://example.com/pricing").await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", legacy_on("https://example.com/plans"))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

// ---- optimize --no-new-campaigns (E45) ----

fn acme_plan_with_new(search: f64, brand: f64, new: f64) -> Value {
    let mut plan = acme_plan(search, brand);
    plan["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "Acme - Generic", "intent": "generic", "daily_budget": new,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "new demand",
         "ad_groups": [{"name": "generic", "theme": "acme generic", "entity_ids": []}]}
    ));
    plan
}

async fn acme_existing_only(on: bool) -> SharedWorkspace {
    let ws = acme_live(Default::default()).await;
    ws.lock()
        .await
        .live
        .as_mut()
        .unwrap()
        .performance
        .no_new_campaigns = on;
    ws
}

#[tokio::test]
async fn e45_refuses_a_new_campaign_and_names_it() {
    let ws = acme_existing_only(true).await;
    let before = ws.lock().await.account.clone();
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan_with_new(20.0, 20.0, 10.0))
        .await;
    assert_eq!(error_codes(&out), ["E45"], "{}", out.content);
    assert!(
        out.content.to_string().contains("Acme - Generic"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
}

#[tokio::test]
async fn e45_is_off_without_the_mode() {
    let ws = acme_existing_only(false).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan_with_new(20.0, 20.0, 10.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn e45_accepts_existing_campaigns_and_a_takeover() {
    let ws = acme_existing_only(true).await;
    let mut plan = acme_plan(20.0, 20.0);
    plan["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "acme - legacy", "intent": "generic", "daily_budget": 10.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "takes it over",
         "ad_groups": [{"name": "generic", "theme": "acme generic", "entity_ids": []}]}
    ));
    let out = plan_tools(&ws).await.call("set_account_plan", plan).await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn e45_mode_lets_the_budgets_sum_below_the_daily_budget() {
    let ws = acme_existing_only(true).await;
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(20.0, 20.0)).await;
    assert!(!out.is_error, "leftover stays unused: {}", out.content);
    let out = t.call("set_account_plan", acme_plan(40.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E06"], "{}", out.content);
    let off = acme_existing_only(false).await;
    let out = plan_tools(&off)
        .await
        .call("set_account_plan", acme_plan(20.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E06"], "{}", out.content);
}

// ---- generate --alongside (E51, FIXED) ----

async fn acme_alongside(alongside: bool, plan_fixed: bool) -> SharedWorkspace {
    let ws = acme_live(Default::default()).await;
    {
        let mut guard = ws.lock().await;
        let p = &mut guard.live.as_mut().unwrap().performance;
        p.alongside = alongside;
        p.plan_fixed = plan_fixed;
    }
    ws
}

fn alongside_plan_with_legacy() -> Value {
    let mut plan = acme_plan(20.0, 20.0);
    plan["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "acme - legacy", "intent": "generic", "daily_budget": 10.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "takes it over",
         "ad_groups": [{"name": "generic", "theme": "acme generic", "entity_ids": []}]}
    ));
    plan
}

#[tokio::test]
async fn e51_refuses_the_name_of_a_live_campaign_outside_the_run() {
    let ws = acme_alongside(true, false).await;
    let before = ws.lock().await.account.clone();
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", alongside_plan_with_legacy())
        .await;
    assert_eq!(error_codes(&out), ["E51"], "{}", out.content);
    assert!(
        out.content.to_string().contains("acme - legacy"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
}

#[tokio::test]
async fn e51_lets_the_run_keep_its_own_campaigns_and_is_off_without_the_mode() {
    let own = acme_alongside(true, false).await;
    let out = plan_tools(&own)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "the run's own campaigns: {}", out.content);
    let off = acme_alongside(false, false).await;
    let out = plan_tools(&off)
        .await
        .call("set_account_plan", alongside_plan_with_legacy())
        .await;
    assert!(
        !out.is_error,
        "a takeover without the mode: {}",
        out.content
    );
}

#[tokio::test]
async fn a_fixed_plan_refuses_set_account_plan_and_says_so_in_get_business() {
    let ws = acme_alongside(true, true).await;
    let before = ws.lock().await.account.clone();
    let t = plan_tools(&ws).await;
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["FIXED"], "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t.call("get_business", json!({})).await;
    assert_eq!(out.content["result"]["plan_fixed"], true);
    let off = acme_alongside(true, false).await;
    let out = plan_tools(&off).await.call("get_business", json!({})).await;
    assert!(out.content["result"].get("plan_fixed").is_none());
}

#[tokio::test]
async fn get_business_shows_the_mode_only_when_on() {
    let on = acme_existing_only(true).await;
    let out = plan_tools(&on).await.call("get_business", json!({})).await;
    assert_eq!(out.content["result"]["no_new_campaigns"], true);
    let off = acme_existing_only(false).await;
    let out = plan_tools(&off).await.call("get_business", json!({})).await;
    assert!(out.content["result"].get("no_new_campaigns").is_none());
}

// ---- optimize --only-campaign and --only-group (E47) ----

async fn acme_scoped(campaigns: &[&str], groups: &[(&str, &str)]) -> SharedWorkspace {
    let ws = acme_live(Default::default()).await;
    {
        let mut guard = ws.lock().await;
        let p = &mut guard.live.as_mut().unwrap().performance;
        p.scope = crate::perf::Scope {
            campaigns: campaigns.iter().map(|c| (*c).to_string()).collect(),
            groups: groups
                .iter()
                .map(|(campaign, group)| crate::perf::ScopedGroup {
                    campaign: (*campaign).into(),
                    group: (*group).into(),
                })
                .collect(),
        };
        p.no_new_campaigns = true;
    }
    ws
}

/// A plan with the Search campaign only, with the given budget and groups.
fn acme_search_plan(budget: f64, groups: &[&str]) -> Value {
    let groups: Vec<Value> = groups
        .iter()
        .map(|g| json!({"name": g, "theme": "acme plans", "entity_ids": []}))
        .collect();
    json!({"campaigns": [
        {"name": "Acme - Search", "intent": "generic", "daily_budget": budget,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "keeps what ran",
         "ad_groups": groups}
    ]})
}

#[tokio::test]
async fn e47_refuses_a_campaign_outside_the_scope_even_one_the_account_has() {
    let ws = acme_scoped(&["Acme - Search"], &[]).await;
    let before = ws.lock().await.account.clone();
    let t = plan_tools(&ws).await;
    // Brand is a campaign of the run's base account that the scope leaves out.
    let out = t.call("set_account_plan", acme_plan(20.0, 20.0)).await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    assert!(out.content.to_string().contains("Acme - Brand"));
    // The takeover of a campaign outside the run is E47 too, where the mode alone allows it.
    let mut takeover = acme_search_plan(20.0, &["plans"]);
    takeover["campaigns"].as_array_mut().unwrap().push(json!(
        {"name": "acme - legacy", "intent": "generic", "daily_budget": 10.0,
         "bid_strategy": {"type": "manual_cpc"}, "rationale": "takes it over",
         "ad_groups": [{"name": "generic", "theme": "acme generic", "entity_ids": []}]}
    ));
    let out = t.call("set_account_plan", takeover).await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t
        .call("set_account_plan", acme_search_plan(20.0, &["plans"]))
        .await;
    assert!(
        !out.is_error,
        "the scoped campaign alone passes: {}",
        out.content
    );
}

#[tokio::test]
async fn a_new_campaign_in_a_scoped_run_is_e45_only() {
    let ws = acme_scoped(&["Acme - Search"], &[]).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan_with_new(20.0, 20.0, 10.0))
        .await;
    let codes = error_codes(&out);
    assert!(codes.contains(&"E45".to_string()), "{codes:?}");
    assert_eq!(codes.iter().filter(|c| *c == "E45").count(), 1);
    assert_eq!(
        codes.iter().filter(|c| *c == "E47").count(),
        1,
        "{codes:?}: Brand only"
    );
}

#[tokio::test]
async fn e47_keeps_the_budget_of_a_campaign_that_is_in_only_for_a_group() {
    let ws = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    let before = ws.lock().await.account.clone();
    let t = plan_tools(&ws).await;
    let out = t
        .call("set_account_plan", acme_search_plan(20.0, &["plans"]))
        .await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    let text = out.content.to_string();
    assert!(
        text.contains("daily_budget") && text.contains("30"),
        "{text}"
    );
    assert!(text.contains("--only-group"), "{text}");
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t
        .call("set_account_plan", acme_search_plan(30.0, &["plans"]))
        .await;
    assert!(!out.is_error, "the live budget is kept: {}", out.content);
}

#[tokio::test]
async fn e47_keeps_the_budget_even_when_the_campaign_spends_without_converting() {
    // E27 would ask for a lower budget on such a campaign: E47 holds it where it is.
    let ws = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        live.performance.campaigns[0].stalled = true;
    }
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_search_plan(30.0, &["plans"]))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn e47_refuses_a_kind_or_a_bid_strategy_other_than_the_one_that_ran() {
    let ws = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    let guard = ws.lock().await;
    let live = guard.live.as_ref().unwrap();
    let mut changed = live.baseline.campaigns[0].clone();
    assert!(live.scope_issues(std::slice::from_ref(&changed)).is_empty());
    changed.kind = CampaignKind::DemandGen;
    changed.bid_strategy = crate::google::BidStrategy::MaximizeConversions;
    let issues = live.scope_issues(&[changed]);
    let paths: Vec<&str> = issues.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["campaigns[0].kind", "campaigns[0].bid_strategy"]);
    assert!(issues.iter().all(|i| i.code == "E47"));
}

#[tokio::test]
async fn e47_compares_the_whole_bid_strategy_not_only_its_label() {
    use crate::google::{BidStrategy, Cents};
    let ws = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    let mut guard = ws.lock().await;
    let live = guard.live.as_mut().unwrap();
    live.baseline.campaigns[0].bid_strategy = BidStrategy::MaximizeClicks {
        max_cpc: Some(Cents(100)),
    };
    let mut planned = live.baseline.campaigns[0].clone();
    assert!(live.scope_issues(std::slice::from_ref(&planned)).is_empty());
    planned.bid_strategy = BidStrategy::MaximizeClicks {
        max_cpc: Some(Cents(150)),
    };
    let issues = live.scope_issues(&[planned]);
    let paths: Vec<&str> = issues.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["campaigns[0].bid_strategy"]);
    assert!(issues.iter().all(|i| i.code == "E47"));
}

#[tokio::test]
async fn e47_lists_only_the_scoped_groups_of_a_group_only_campaign() {
    let ws = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    let before = ws.lock().await.account.clone();
    let t = plan_tools(&ws).await;
    let out = t
        .call(
            "set_account_plan",
            acme_search_plan(30.0, &["plans", "extra"]),
        )
        .await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    assert!(
        out.content.to_string().contains("'extra'"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );
    let out = t
        .call("set_account_plan", acme_search_plan(30.0, &["plans"]))
        .await;
    assert!(!out.is_error, "{}", out.content);
    // A whole campaign in scope takes a new group as always.
    let whole = acme_scoped(&["Acme - Search"], &[]).await;
    let out = plan_tools(&whole)
        .await
        .call(
            "set_account_plan",
            acme_search_plan(20.0, &["plans", "extra"]),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn e47_refuses_campaign_negatives_and_assets_on_a_group_only_campaign() {
    let negatives = json!({"negatives": [{"text": "free", "match": "phrase"}]});
    let scoped = acme_scoped(&[], &[("Acme - Search", "plans")]).await;
    plan_tools(&scoped)
        .await
        .call("set_account_plan", acme_search_plan(30.0, &["plans"]))
        .await;
    let before = scoped.lock().await.account.clone();
    let t = campaign_tools(&scoped, "acme-search").await;
    let out = t.call("set_campaign_negatives", negatives.clone()).await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    let out = t
        .call(
            "set_assets",
            json!({"sitelinks": [], "callouts": [], "snippets": []}),
        )
        .await;
    assert_eq!(error_codes(&out), ["E47"], "{}", out.content);
    assert_eq!(
        scoped.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    let whole = acme_scoped(&["Acme - Search"], &[]).await;
    plan_tools(&whole)
        .await
        .call("set_account_plan", acme_search_plan(20.0, &["plans"]))
        .await;
    let t = campaign_tools(&whole, "acme-search").await;
    let out = t.call("set_campaign_negatives", negatives).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(whole.lock().await.account.campaigns[0].negatives.len(), 1);
}

#[tokio::test]
async fn a_group_only_campaign_is_not_asked_for_assets_it_cannot_set() {
    let assets_missing = |out: &ToolOutput| {
        out.content["result"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "campaign.assets")
    };
    for (scoped, expected) in [(true, false), (false, true)] {
        let ws = if scoped {
            acme_scoped(&[], &[("Acme - Search", "plans")]).await
        } else {
            acme_scoped(&["Acme - Search"], &[]).await
        };
        let budget = if scoped { 30.0 } else { 20.0 };
        plan_tools(&ws)
            .await
            .call("set_account_plan", acme_search_plan(budget, &["plans"]))
            .await;
        let out = campaign_tools(&ws, "acme-search")
            .await
            .call("validate", json!({}))
            .await;
        assert_eq!(
            assets_missing(&out),
            expected,
            "group only: {scoped}: {}",
            out.content
        );
    }
}

async fn acme_with_other_group_running(scoped: bool) -> SharedWorkspace {
    let ws = if scoped {
        acme_scoped(&[], &[("Acme - Search", "plans")]).await
    } else {
        acme_scoped(&["Acme - Search"], &[]).await
    };
    {
        let mut guard = ws.lock().await;
        let live = guard.live.as_mut().unwrap();
        live.performance.campaigns[0].ad_groups = vec![crate::perf::AdGroupPerf {
            name: "other".into(),
            keywords: vec![crate::perf::KeywordPerf {
                not_serving: false,
                text: "acme other".into(),
                match_type: None,
                live_status: None,
                status_reasons: String::new(),
                signals: Vec::new(),
                max_cpc: None,
                quality_score: None,
                first_page_bid: None,
                top_of_page_bid: None,
                metrics: crate::perf::Metrics {
                    impressions: 500,
                    ..Default::default()
                },
            }],
            ..Default::default()
        }];
    }
    ws
}

#[tokio::test]
async fn e25_asks_nothing_of_a_group_outside_the_scope() {
    let inside = acme_with_other_group_running(false).await;
    let out = plan_tools(&inside)
        .await
        .call("set_account_plan", acme_search_plan(20.0, &["plans"]))
        .await;
    assert_eq!(
        error_codes(&out),
        ["E25"],
        "a group in scope: {}",
        out.content
    );
    let outside = acme_with_other_group_running(true).await;
    let out = plan_tools(&outside)
        .await
        .call("set_account_plan", acme_search_plan(30.0, &["plans"]))
        .await;
    assert!(!out.is_error, "a group outside the scope: {}", out.content);
}

#[tokio::test]
async fn get_business_shows_the_scope_only_when_it_is_set() {
    let ws = acme_scoped(&["Acme - Brand"], &[("Acme - Search", "plans")]).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let scope = &out.content["result"]["scope"];
    assert_eq!(scope["campaigns"][0], "Acme - Brand");
    assert_eq!(scope["groups"][0], "Acme - Search / plans");
    let off = acme_existing_only(true).await;
    let out = plan_tools(&off).await.call("get_business", json!({})).await;
    assert!(out.content["result"].get("scope").is_none());
}

// ---- optimize: final_url_set (E46) ----

fn setting(entries: &[(&str, &str)], base: crate::input::Guardrails) -> crate::input::Guardrails {
    crate::input::Guardrails {
        final_url_set: entries
            .iter()
            .map(|(n, u)| (n.to_string(), u.to_string()))
            .collect(),
        ..base
    }
}

const FEED_PAGE: &str = "https://example.com/pricing";

#[tokio::test]
async fn a_group_on_another_page_than_final_url_set_is_refused_e46() {
    let g = setting(&[("Acme - Search / plans", FEED_PAGE)], Default::default());
    let ws = acme_live(g).await;
    let t = plan_tools(&ws).await;
    let before = ws.lock().await.account.clone();
    let other = with_url(acme_plan(30.0, 20.0), "https://example.com/plans");
    let out = t.call("set_account_plan", other).await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
    let text = out.content.to_string();
    assert!(text.contains("Acme - Search / plans"), "{text}");
    assert!(
        text.contains("https://example.com/plans"),
        "planned: {text}"
    );
    assert!(text.contains(FEED_PAGE), "forced: {text}");
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    let same = with_url(acme_plan(30.0, 20.0), "https://example.com/pricing/");
    let out = t.call("set_account_plan", same).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, FEED_PAGE, "stored as written");
}

#[tokio::test]
async fn final_url_set_is_ignored_without_a_live_account() {
    let g = setting(&[("Acme - Search / plans", FEED_PAGE)], Default::default());
    let ws = acme_live(g).await;
    ws.lock().await.live = None;
    let other = with_url(acme_plan(30.0, 20.0), "https://example.com/plans");
    let out = plan_tools(&ws).await.call("set_account_plan", other).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://example.com/plans");
}

#[tokio::test]
async fn an_empty_final_url_takes_the_forced_page() {
    let g = setting(&[("Acme - Search / plans", FEED_PAGE)], Default::default());
    let ws = acme_live(g).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, FEED_PAGE);
}

#[tokio::test]
async fn a_campaign_entry_of_final_url_set_covers_its_groups() {
    let g = setting(&[("acme - search", FEED_PAGE)], Default::default());
    let ws = acme_live(g).await;
    let t = plan_tools(&ws).await;
    let other = with_url(acme_plan(30.0, 20.0), "https://example.com/plans");
    let out = t.call("set_account_plan", other).await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, FEED_PAGE);
}

#[tokio::test]
async fn the_forced_page_wins_over_the_lock_and_the_allow_list() {
    let g = setting(&[("Acme - Search / plans", FEED_PAGE)], lock_urls());
    let ws = acme_live(g).await;
    let t = plan_tools(&ws).await;
    // Not in final_url_allow, and the group ran on /plans: it still has to move.
    let out = t.call("set_account_plan", acme_plan(30.0, 20.0)).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, FEED_PAGE);
    let moved = with_url(acme_plan(30.0, 20.0), FEED_PAGE);
    assert!(!t.call("set_account_plan", moved).await.is_error);

    // Staying on the live page is E46 now, not E43.
    let stay = with_url(acme_plan(30.0, 20.0), "https://example.com/plans");
    let out = t.call("set_account_plan", stay).await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
}

#[tokio::test]
async fn a_forced_page_off_the_site_is_still_e07() {
    let g = setting(
        &[("Acme - Search / plans", "https://other.org/x")],
        Default::default(),
    );
    let ws = acme_live(g).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert_eq!(error_codes(&out), ["E07"], "{}", out.content);
}

#[tokio::test]
async fn the_campaign_mission_refuses_a_page_off_final_url_set_e46() {
    let g = setting(&[("Acme - Search / plans", FEED_PAGE)], Default::default());
    let ws = acme_live(g).await;
    let out = plan_tools(&ws)
        .await
        .call("set_account_plan", acme_plan(30.0, 20.0))
        .await;
    assert!(!out.is_error, "{}", out.content);
    // A plan stored before the set, or a guardrails file replaced on resume.
    ws.lock().await.account.campaigns[0].planned_ad_groups[0].final_url =
        "https://example.com/plans".into();
    let t = campaign_tools(&ws, "acme-search").await;
    t.call("get_ad_group_performance", json!({"ad_group": "plans"}))
        .await;
    let before = ws.lock().await.account.clone();
    let out = t.call("upsert_ad_group", acme_rsa_args()).await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    ws.lock().await.account.campaigns[0].planned_ad_groups[0].final_url = FEED_PAGE.into();
    let out = t.call("upsert_ad_group", acme_rsa_args()).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    assert_eq!(guard.account.campaigns[0].ad_groups[0].final_url, FEED_PAGE);
}

/// A Demand Gen group with two enabled live ads (image and video) on /comunidade, locked, with
/// /app allowed. `set` is the final_url_set of the run.
async fn vinellu_live(set: bool) -> SharedWorkspace {
    use crate::perf::{AdGroupPerf, AdPerf, LiveStatus, Metrics};
    let ws = acme_demand_gen_live().await;
    let site = "https://vinellu.com";
    let group = "Descobrir vinhos";
    let mut guard = ws.lock().await;
    guard.input.business.url = site.into();
    guard.input.business.pages = ["app", "comunidade"]
        .iter()
        .map(|p| crate::input::Page {
            name: (*p).into(),
            url: format!("{site}/{p}"),
        })
        .collect();
    let mut rules = lock_urls_allowing(&[&format!("{site}/app")]);
    if set {
        rules = setting(
            &[(&format!("Acme - Search / {group}"), &format!("{site}/app"))],
            rules,
        );
    }
    guard.input.guardrails = rules;
    let live = guard.live.as_mut().unwrap();
    live.baseline.campaigns[1].ad_groups[0].final_url = site.into();
    live.baseline.campaigns[0].asset_groups[0].name = group.into();
    live.baseline.campaigns[0].asset_groups[0].final_url = format!("{site}/comunidade");
    let ad = |id: &str, ad_type: &str| AdPerf {
        id: id.into(),
        status: Some(LiveStatus::Enabled),
        ad_type: ad_type.into(),
        final_url: format!("{site}/comunidade"),
        metrics: Metrics {
            impressions: 10,
            ..Default::default()
        },
        ..Default::default()
    };
    live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
        name: group.into(),
        ads: vec![ad("ad-1", "Image ad"), ad("ad-2", "Video ad")],
        ..Default::default()
    }];
    drop(guard);
    ws
}

fn vinellu_plan(url: &str) -> Value {
    let mut plan = with_url(demand_gen_plan(), url);
    plan["campaigns"][0]["ad_groups"][0]["name"] = json!("Descobrir vinhos");
    plan
}

#[tokio::test]
async fn vinellu_final_url_set_forces_the_demand_gen_group_to_app() {
    let ws = vinellu_live(true).await;
    let plan_t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let before = ws.lock().await.account.clone();
    let out = plan_t
        .call(
            "set_account_plan",
            vinellu_plan("https://vinellu.com/comunidade"),
        )
        .await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
    assert_eq!(ws.lock().await.account, before);

    let out = plan_t.call("set_account_plan", vinellu_plan("")).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://vinellu.com/app");

    let kind = MissionKind::Campaign {
        slug: "acme-search".into(),
    };
    let t = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    t.call(
        "get_ad_group_performance",
        json!({"ad_group": "Descobrir vinhos"}),
    )
    .await;
    let args = json!({"name": "Descobrir vinhos", "business_name": "Vinellu",
        "headlines": texts("New title", 5),
        "long_headlines": [],
        "descriptions": ["Every wine in one place", "Compare wines and join today"],
        "search_themes": []});
    let out = t.call("upsert_asset_group", args).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    assert_eq!(
        guard.account.campaigns[0].asset_groups[0].final_url,
        "https://vinellu.com/app"
    );
}

#[tokio::test]
async fn upsert_asset_group_refuses_a_page_off_final_url_set_e46() {
    let ws = vinellu_live(true).await;
    let plan_t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let out = plan_t.call("set_account_plan", vinellu_plan("")).await;
    assert!(!out.is_error, "{}", out.content);
    let kind = MissionKind::Campaign {
        slug: "acme-search".into(),
    };
    let t = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    t.call(
        "get_ad_group_performance",
        json!({"ad_group": "Descobrir vinhos"}),
    )
    .await;
    let args = json!({"name": "Descobrir vinhos", "business_name": "Vinellu",
        "headlines": texts("New title", 5),
        "long_headlines": [],
        "descriptions": ["Every wine in one place", "Compare wines and join today"],
        "search_themes": []});

    // Failing case: a plan stored before the set, or a guardrails file replaced on resume,
    // leaves the planned group on /comunidade.
    ws.lock().await.account.campaigns[0].planned_ad_groups[0].final_url =
        "https://vinellu.com/comunidade".into();
    let before = ws.lock().await.account.clone();
    let out = t.call("upsert_asset_group", args.clone()).await;
    assert_eq!(error_codes(&out), ["E46"], "{}", out.content);
    assert!(
        out.content.to_string().contains("guardrails.final_url_set"),
        "{}",
        out.content
    );
    assert_eq!(
        ws.lock().await.account,
        before,
        "a refused call changes nothing"
    );

    // Passing case: the planned group is on the forced page, so the build goes through.
    ws.lock().await.account.campaigns[0].planned_ad_groups[0].final_url =
        "https://vinellu.com/app".into();
    let out = t.call("upsert_asset_group", args).await;
    assert!(!out.is_error, "{}", out.content);
    let guard = ws.lock().await;
    let group = &guard.account.campaigns[0].asset_groups[0];
    assert_eq!(group.name, "Descobrir vinhos");
    assert_eq!(group.final_url, "https://vinellu.com/app");
}

#[tokio::test]
async fn final_url_set_does_not_block_an_app_campaign_mission() {
    let mut p = image_plan_args();
    p["campaigns"][1] = json!({"name": "Vinellu - App", "kind": "app_installs", "intent": "generic",
        "daily_budget": 20.0, "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
        "ad_groups": [{"name": "app", "theme": "app de vinhos"}]});
    let mut input = app_input();
    input.guardrails = setting(
        &[
            ("Vinellu - App", "https://example.com/other"),
            ("Vinellu - App / app", "https://example.com/other"),
        ],
        Default::default(),
    );
    let (ws, out) = plan_with(input, p).await;
    assert!(!out.is_error, "{}", out.content);
    let kind = MissionKind::Campaign {
        slug: "vinellu-app".into(),
    };
    let t = MissionTools::new(ws.clone(), kind, image_settings(), None)
        .await
        .unwrap();
    let out = t
        .call("upsert_asset_group", app_group_args(&texts("Titulo", 5)))
        .await;
    assert!(!out.is_error, "{}", out.content);
}

#[tokio::test]
async fn vinellu_without_final_url_set_stays_on_comunidade() {
    let ws = vinellu_live(false).await;
    let plan_t = MissionTools::new(ws.clone(), MissionKind::Plan, image_settings(), None)
        .await
        .unwrap();
    let out = plan_t.call("set_account_plan", vinellu_plan("")).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(first_group_url(&ws).await, "https://vinellu.com/comunidade");
}

#[tokio::test]
async fn get_business_lists_final_url_set_with_the_page_it_runs_on() {
    let ws = vinellu_live(true).await;
    let out = plan_tools(&ws).await.call("get_business", json!({})).await;
    let set = &out.content["result"]["guardrails"]["final_url_set"];
    assert_eq!(
        set[0]["name"], "Acme - Search / Descobrir vinhos",
        "{}",
        out.content
    );
    assert_eq!(set[0]["final_url"], "https://vinellu.com/app");
    assert_eq!(set[0]["runs_on"], "https://vinellu.com/comunidade");
}
