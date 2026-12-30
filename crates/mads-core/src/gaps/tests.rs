//! A fictional bus ticket marketplace: two stations and five routes in the catalog, a brand
//! campaign with a broad keyword, a dynamic search campaign, a routes campaign and an old paused
//! campaign.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{demand::first_quartile, intent::*, *};
use crate::{
    agent::ScriptedDriver,
    events::EventSink,
    input::CatalogItem,
    perf::{ReportInput, account_detail, read_table},
    testutil,
    tools::{ToolHost, schema::non_portable_keywords},
};

fn item(name: &str, category: &str, aliases: &[&str]) -> CatalogItem {
    CatalogItem {
        id: crate::input::slugify(name),
        name: name.into(),
        url: format!("https://fastbus.example/{}", crate::input::slugify(name)),
        category: category.into(),
        aliases: aliases.iter().map(|a| a.to_string()).collect(),
        third_party: false,
        notes: String::new(),
        image: None,
    }
}

fn catalog() -> Vec<CatalogItem> {
    vec![
        item("Central Station", "Stations", &["central terminal"]),
        item("North Terminal", "Stations", &[]),
        item("Lakeside", "Routes", &[]),
        item("Hillview", "Routes", &["hill view"]),
        item("Riverside", "Routes", &[]),
        item("Lakeside to Hillview", "Routes", &[]),
        item("Hillview to Lakeside", "Routes", &[]),
    ]
}

fn input() -> Input {
    let mut input = testutil::input();
    input.catalog = catalog();
    input.business.brand_terms = vec!["fastbus".into()];
    input
}

const HEAD: &str = "3 de outubro de 2026 - 30 de outubro de 2026\n";

/// "central station" sits in a paused campaign, which only the plain Status column says. The
/// exact "central station phone" is judged navigational. "north terminal tickets" is exact.
fn keywords() -> String {
    let rows = [
        "Ativado,fastbus,Correspondência ampla,Brand,Main,Qualificado,\"2.000\",\"40,00\",80,\"8,00\"",
        "Ativado,\"\"\"lakeside\"\"\",Correspondência de frase,Routes,Lakeside,Qualificado,400,\"25,00\",50,\"5,00\"",
        "Ativado,\"\"\"bus to hill view\"\"\",Correspondência de frase,Routes,Hillview,Qualificado,300,\"15,00\",30,\"3,00\"",
        "Ativado,\"[central station phone]\",Correspondência exata,Routes,Phone,Qualificado,10,\"0,00\",0,\"0,00\"",
        "Ativado,\"[north terminal tickets]\",Correspondência exata,Routes,North,Qualificado,30,\"0,00\",0,\"0,00\"",
        "Ativado,\"\"\"central station\"\"\",Correspondência de frase,Antiga,Central,Campanha pausada,0,\"0,00\",0,\"0,00\"",
    ];
    format!(
        "Relatório de palavras-chave da rede de pesquisa\n{HEAD}\
         Status da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\n{}\n",
        rows.join("\n")
    )
}

fn terms() -> String {
    let rows = [
        "ticket from central station,Correspondência ampla,Nenhum,Brand,Main,40,1000,\"20,00\",\"1,00\"",
        "central terminal bus,,Nenhum,DSA,All pages,25,600,\"12,00\",\"0,00\"",
        "central station phone,Correspondência ampla,Nenhum,Brand,Main,20,200,\"4,00\",\"0,00\"",
        "central station jobs,Correspondência ampla,Excluída,Brand,Main,3,50,\"1,50\",\"0,00\"",
        "central station tickets,Correspondência ampla,Excluída,Brand,Main,2,30,\"1,00\",\"0,00\"",
        "central station tickets,,Nenhum,DSA,All pages,4,50,\"2,00\",\"0,00\"",
        "fastbus central station,Correspondência ampla,Nenhum,Brand,Main,8,100,\"4,00\",\"0,00\"",
        "north terminal,,Nenhum,DSA,All pages,2,40,\"1,00\",\"0,00\"",
        "north terminal tickets,Correspondência exata,Nenhum,Routes,North,3,30,\"1,50\",\"0,00\"",
        "north terminal bus,,Nenhum,DSA,All pages,30,500,\"15,00\",\"0,00\"",
        "lakeside tickets,Correspondência de frase,Nenhum,Routes,Lakeside,50,400,\"25,00\",\"5,00\"",
        "bus to hill view,Correspondência de frase,Nenhum,Routes,Hillview,30,300,\"15,00\",\"3,00\"",
        "cheap bus,Correspondência ampla,Nenhum,Brand,Main,30,900,\"9,00\",\"0,00\"",
        "fastbus app,Correspondência ampla,Nenhum,Brand,Main,5,50,\"1,00\",\"0,00\"",
        "riverside hillview,Correspondência ampla,Nenhum,Brand,Main,5,61,\"2,00\",\"0,00\"",
        "lakeside hillview,Correspondência ampla,Nenhum,Brand,Main,4,60,\"2,00\",\"0,00\"",
        "hillview to lakeside,Correspondência ampla,Nenhum,Brand,Main,6,70,\"3,00\",\"0,00\"",
    ];
    format!(
        "Relatório de termos de pesquisa\n{HEAD}\
         Termo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\n{}\n",
        rows.join("\n")
    )
}

fn detail(files: &[(&str, String)]) -> AccountDetail {
    let files: Vec<ReportInput> = files
        .iter()
        .map(|(name, body)| (name.to_string(), read_table(body.as_bytes())))
        .collect();
    account_detail(&files)
}

fn account() -> AccountDetail {
    detail(&[("palavras.csv", keywords()), ("termos.csv", terms())])
}

/// The model judged the phone searches navigational.
fn book() -> IntentBook {
    let mut b = IntentBook::default();
    b.intents
        .insert("central station phone".into(), SearchIntent::Navigational);
    b
}

fn gaps() -> Gaps {
    find_gaps(&input(), &account(), &book()).unwrap()
}

fn product<'a>(g: &'a Gaps, id: &str) -> &'a ProductGap {
    g.products.iter().find(|p| p.id == id).unwrap()
}

fn texts(p: &ProductGap, f: impl Fn(&TermDemand) -> bool) -> Vec<&str> {
    p.terms
        .iter()
        .filter(|t| f(t))
        .map(|t| t.text.as_str())
        .collect()
}

#[test]
fn a_name_matches_by_every_word_in_any_order_and_through_aliases() {
    let m = Matcher::new(&catalog());
    assert_eq!(m.hit("ticket from central station"), Hit::Product(0));
    assert_eq!(m.hit("station central"), Hit::Product(0), "any order");
    assert_eq!(m.hit("Central Terminal bus"), Hit::Product(0), "an alias");
    assert_eq!(m.hit("bus to hill view"), Hit::Product(3), "an alias");
    assert_eq!(m.hit("central bus"), Hit::None, "every word is needed");
    assert_eq!(m.hit("cheap bus"), Hit::None);
}

#[test]
fn connectors_are_not_required_and_the_most_specific_name_wins() {
    let mut cat = catalog();
    cat.push(item("Rio de Janeiro", "Routes", &[]));
    let m = Matcher::new(&cat);
    assert_eq!(m.hit("passagem rio janeiro"), Hit::Product(7));
    assert_eq!(
        m.hit("central station to lakeside"),
        Hit::Product(0),
        "two words beat one"
    );
}

#[test]
fn the_same_words_are_told_apart_by_their_order_in_the_search() {
    let m = Matcher::new(&catalog());
    assert_eq!(m.hit("lakeside hillview"), Hit::Product(5));
    assert_eq!(m.hit("bus hillview to lakeside"), Hit::Product(6));
    let wine = Matcher::new(&[
        item("Malbec Reserva", "Wines", &[]),
        item("Reserva Malbec", "Wines", &[]),
    ]);
    assert_eq!(wine.hit("reserva x malbec"), Hit::Product(1));
    assert_eq!(
        wine.hit("malbec reserva malbec"),
        Hit::Split(vec![0, 1]),
        "both orders are there"
    );
}

#[test]
fn different_names_that_tie_split_the_search() {
    let m = Matcher::new(&catalog());
    assert_eq!(m.hit("riverside hillview"), Hit::Split(vec![3, 4]));
}

#[test]
fn the_bar_is_the_first_quartile_or_the_smallest_group() {
    assert_eq!(first_quartile(vec![]), 0);
    assert_eq!(first_quartile(vec![80, 30, 50]), 30, "under 8 groups");
    assert_eq!(first_quartile(vec![8, 7, 6, 5, 4, 3, 2, 1]), 2);
    assert_eq!(
        first_quartile((1..=9).collect()),
        3,
        "nearest rank, ceil(9/4) = 3"
    );
}

#[test]
fn the_bars_come_from_this_account() {
    let b = gaps().bars;
    assert_eq!(
        b.groups_with_clicks, 3,
        "groups without clicks are not counted"
    );
    assert_eq!(b.demand_clicks, 30);
    assert_eq!(b.judge_impressions, 300);
    assert_eq!(
        b.reference_ctr_pct,
        Some(11.37),
        "83 clicks over 730 impressions of the exact and phrase terms"
    );
}

#[test]
fn a_keyword_of_a_paused_campaign_or_with_another_intent_covers_nothing() {
    let g = gaps();
    let p = product(&g, "central-station");
    assert!(
        p.owners.is_empty(),
        "paused by the plain Status column, and judged navigational: {:?}",
        p.owners
    );
    assert_eq!(p.path, GapPath::NewCampaign);
}

#[test]
fn open_demand_holds_the_commercial_searches_no_keyword_reaches() {
    let g = gaps();
    let p = product(&g, "central-station");
    assert_eq!(
        p.open.clicks, 82,
        "40 + 25 + 3 + 6 + 8: alias, excluded and brand count"
    );
    assert_eq!(p.open.impressions, 1830);
    assert_eq!(p.other_intent_clicks, 20, "the phone search is left out");
    assert!(p.weak_ctr, "4.48% is more than 30% under 11.37%");
}

#[test]
fn a_keyword_covers_only_the_searches_its_match_type_reaches() {
    let g = gaps();
    let p = product(&g, "north-terminal");
    assert_eq!(p.owners.len(), 1);
    assert_eq!(
        texts(p, |t| t.covered_by.is_some()),
        ["north terminal tickets"]
    );
    assert_eq!(p.covered.clicks, 3);
    assert_eq!(
        p.open.clicks, 32,
        "the exact keyword does not reach the other searches"
    );
    assert_eq!(
        p.path,
        GapPath::NewCampaign,
        "an owner does not hide open demand"
    );
}

#[test]
fn a_keyword_through_an_alias_covers_the_product() {
    let g = gaps();
    let hill = product(&g, "hillview");
    assert_eq!(hill.path, GapPath::Covered);
    assert_eq!(hill.owners[0].keyword, "bus to hill view");
    assert_eq!(hill.covered.clicks, 30);
    assert_eq!(product(&g, "lakeside").path, GapPath::Covered);
}

#[test]
fn a_split_search_divides_its_clicks_and_keeps_the_total() {
    let g = gaps();
    let share = |id: &str| {
        product(&g, id)
            .terms
            .iter()
            .find(|t| t.text == "riverside hillview")
            .map(|t| (t.metrics.clicks, t.metrics.impressions, t.split))
    };
    assert_eq!(
        share("hillview"),
        Some((3, 31, true)),
        "the remainder goes first"
    );
    assert_eq!(share("riverside"), Some((2, 30, true)));
    assert_eq!(g.split.len(), 1);
    assert_eq!(g.split[0].products, ["Hillview", "Riverside"]);
    assert_eq!(product(&g, "riverside").path, GapPath::Watch);
}

#[test]
fn the_order_of_the_words_sends_a_search_to_its_route() {
    let g = gaps();
    assert_eq!(product(&g, "lakeside-to-hillview").open.clicks, 4);
    assert_eq!(product(&g, "hillview-to-lakeside").open.clicks, 6);
}

#[test]
fn seeds_are_open_searches_that_are_not_brand_split_or_excluded_everywhere() {
    let g = gaps();
    assert_eq!(g.campaigns.len(), 1);
    let c = &g.campaigns[0];
    assert_eq!(c.name, "Gaps: Stations");
    let ids: Vec<&str> = c.product.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        ["central-station", "north-terminal"],
        "most open cost first"
    );
    assert!(c.product.iter().all(|p| !p.approved));
    assert_eq!(c.product[0].priority, Priority::High);
    assert_eq!(
        c.product[0].keywords,
        [
            "ticket from central station",
            "central terminal bus",
            "central station tickets"
        ],
        "jobs is excluded everywhere, the brand and the phone searches are out"
    );
    assert_eq!(
        c.product[1].keywords,
        ["north terminal bus", "north terminal"]
    );
}

fn negatives(g: &Gaps) -> Vec<(&str, Vec<&str>)> {
    g.campaigns[0]
        .live_negative
        .iter()
        .map(|n| {
            (
                n.campaign.as_str(),
                n.keywords.iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

/// Brand already excludes "central station tickets", so only DSA gets it.
#[test]
fn each_live_campaign_gets_the_seeds_it_still_serves_as_negatives() {
    let g = gaps();
    assert_eq!(
        negatives(&g),
        [
            ("Brand", vec!["ticket from central station"]),
            (
                "DSA",
                vec![
                    "central terminal bus",
                    "central station tickets",
                    "north terminal bus",
                    "north terminal"
                ]
            ),
        ]
    );
}

/// "Antiga" served "north terminal bus", but every keyword of it is stopped: no negative.
#[test]
fn a_stopped_campaign_gets_no_negative() {
    let served = format!(
        "{}north terminal bus,,Nenhum,Antiga,Central,0,10,\"0,00\",\"0,00\"\n",
        terms()
    );
    let d = detail(&[("palavras.csv", keywords()), ("termos.csv", served)]);
    let g = find_gaps(&input(), &d, &book()).unwrap();
    assert!(
        negatives(&g).iter().all(|(c, _)| *c != "Antiga"),
        "{:?}",
        negatives(&g)
    );
}

#[test]
fn a_name_the_account_has_gets_a_number() {
    let taken = keywords().replace(",Antiga,Central,", ",Gaps: Stations,Central,");
    let d = detail(&[("palavras.csv", taken), ("termos.csv", terms())]);
    let g = find_gaps(&input(), &d, &book()).unwrap();
    assert_eq!(g.campaigns[0].name, "Gaps: Stations 2");
}

/// "Rosé" and "Rose" differ by `normalize` and make the same slug, the id of the
/// campaign mission: `generate --alongside` would refuse the pair.
#[test]
fn block_names_are_unique_by_slug_too() {
    let mut i = input();
    i.catalog[0].category = "Rosé".into();
    i.catalog[1].category = "Rose".into();
    let g = find_gaps(&i, &account(), &book()).unwrap();
    let names: Vec<&str> = g.campaigns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Gaps: Rosé", "Gaps: Rose 2"]);
    let slugs: std::collections::BTreeSet<String> =
        names.iter().map(|n| crate::input::slugify(n)).collect();
    assert_eq!(slugs.len(), 2, "{names:?}");
}

#[test]
fn an_empty_category_is_the_catalog_campaign() {
    let mut i = input();
    for item in &mut i.catalog {
        item.category.clear();
    }
    let g = find_gaps(&i, &account(), &book()).unwrap();
    assert_eq!(g.campaigns[0].name, "Gaps: catalog");
}

#[test]
fn searches_no_product_matches_are_listed_without_the_brand() {
    let g = gaps();
    let unmatched: Vec<&str> = g.unmatched.iter().map(|t| t.term.text.as_str()).collect();
    assert_eq!(
        unmatched,
        ["cheap bus"],
        "\"fastbus app\" is about the brand"
    );
}

#[test]
fn every_text_counts_as_commercial_until_it_is_judged() {
    let none = find_gaps(&input(), &account(), &IntentBook::default()).unwrap();
    let p = product(&none, "central-station");
    assert_eq!(p.other_intent_clicks, 0);
    assert!(
        p.owners
            .iter()
            .any(|o| o.keyword == "central station phone"),
        "an unjudged keyword covers"
    );
    assert_eq!(
        texts(p, |t| t.covered_by.is_some()),
        ["central station phone"],
        "the exact keyword reaches its own search"
    );
    assert_eq!(gaps().unjudged, 14);
}

#[test]
fn texts_to_judge_are_the_unjudged_ones_most_clicks_first() {
    let texts = texts_to_judge(&input(), &account(), &book(), 3);
    assert_eq!(
        texts,
        [
            "lakeside",
            "lakeside tickets",
            "ticket from central station"
        ]
    );
    let all = texts_to_judge(&input(), &account(), &book(), 100);
    assert_eq!(all.len(), 14);
    assert!(
        !all.iter().any(|t| t == "central station phone"),
        "judged already"
    );
    assert!(!all.iter().any(|t| t == "cheap bus"), "no product");
}

#[test]
fn both_reports_are_required() {
    let d = detail(&[("palavras.csv", keywords())]);
    assert_eq!(
        find_gaps(&input(), &d, &book()),
        Err(GapsError::MissingReports(vec![ReportKind::SearchTerms]))
    );
}

#[test]
fn a_catalog_is_required() {
    let mut no_catalog = input();
    no_catalog.catalog.clear();
    assert_eq!(
        find_gaps(&no_catalog, &account(), &book()),
        Err(GapsError::NoCatalog)
    );
}

#[test]
fn gaps_toml_reads_back_with_every_product_unapproved() {
    let g = gaps();
    let text = render_toml(&g).unwrap();
    assert_eq!(text.matches("approved = false").count(), 2, "{text}");
    #[derive(Deserialize)]
    struct File {
        campaign: Vec<SuggestedCampaign>,
    }
    let back: File = toml::from_str(&text).unwrap();
    assert_eq!(back.campaign, g.campaigns);
    let unknown = text.replacen("approved = false", "approved = false\nbudget = 10", 1);
    assert!(
        toml::from_str::<File>(&unknown).is_err(),
        "unknown fields are refused"
    );
}

#[test]
fn gaps_md_shows_how_it_read_the_account_and_what_it_found() {
    let md = render_md(&gaps());
    for line in [
        "- Demand: 30 open clicks, the smallest of the 3 ad groups with clicks.",
        "- Searches judged navigational or informational, left out: 20 clicks.",
        "- Not judged, counted as commercial: 14 searches and keywords.",
        "Performance Max does not show its searches",
        "### Gaps: Stations",
        "| Central Station | 82 | 1830 | 4.48% (ref. 11.37%) | 40.50 | 1.00 | 0 | Brand, DSA | high |",
        "| North Terminal | 32 | 540 | 5.93% (ref. 11.37%) | 16.00 | 0.00 | 3 | DSA | high |",
        "- \"cheap bus\": 30 clicks, in Brand.",
        "- \"riverside hillview\": 5 clicks, in Brand (Hillview, Riverside).",
        "0 of 7 products had no search in the reports.",
    ] {
        assert!(md.contains(line), "missing {line:?} in:\n{md}");
    }
}

#[test]
fn a_file_that_is_not_a_report_is_named_in_gaps_md() {
    let d = detail(&[
        ("notes.csv", "foo,bar\n1,2\n".to_string()),
        ("palavras.csv", keywords()),
        ("termos.csv", terms()),
    ]);
    let md = render_md(&find_gaps(&input(), &d, &book()).unwrap());
    assert!(
        md.contains("- Not read, not a known report: notes.csv: "),
        "{md}"
    );
}

#[test]
fn a_long_campaign_shows_the_top_products_and_counts_the_rest() {
    let mut g = gaps();
    let first = g.campaigns[0].product[0].clone();
    g.campaigns[0].product = vec![first; LIST_ROWS + 3];
    let md = render_md(&g);
    assert_eq!(md.matches("| Central Station |").count(), LIST_ROWS);
    assert!(
        md.contains("And 3 more products, all in `gaps.toml`."),
        "{md}"
    );
}

/// A `|` in a name would end the cell and shift every column after it.
#[test]
fn a_pipe_in_a_name_stays_in_its_cell() {
    let mut g = gaps();
    for p in &mut g.products {
        if p.name == "Central Station" {
            p.name = "Central|Station".into();
        }
    }
    let md = render_md(&g);
    let row = md
        .lines()
        .find(|l| l.starts_with("| Central"))
        .expect("the product row");
    assert!(row.starts_with("| Central\\|Station |"), "{row}");
    assert_eq!(row.replace("\\|", "").matches('|').count(), 10, "{row}");
}

/// A backslash before the pipe must not cancel its escape, and a line break must not end the row.
#[test]
fn a_backslash_or_a_line_break_in_a_name_stays_in_its_cell() {
    let mut g = gaps();
    for p in &mut g.products {
        if p.name == "Central Station" {
            p.name = "Central\\|Station\nNorth".into();
        }
    }
    let md = render_md(&g);
    let row = md
        .lines()
        .find(|l| l.starts_with("| Central"))
        .expect("the product row");
    assert!(row.starts_with("| Central\\\\\\|Station North |"), "{row}");
}

#[test]
fn different_report_periods_are_flagged() {
    let later = terms().replace(HEAD, "1 de setembro de 2026 - 30 de setembro de 2026\n");
    let d = detail(&[("palavras.csv", keywords()), ("termos.csv", later)]);
    let g = find_gaps(&input(), &d, &book()).unwrap();
    assert!(g.mixed_windows);
    assert!(render_md(&g).contains("**The reports cover different periods**"));
}

#[test]
fn each_run_gets_a_new_folder() {
    let out = tempfile::tempdir().unwrap();
    let first = new_folder(out.path()).unwrap();
    let second = new_folder(out.path()).unwrap();
    assert_ne!(first, second);
    write(&first, &gaps()).unwrap();
    assert!(first.join(GAPS_MD).is_file() && first.join(GAPS_TOML).is_file());
    let name = second.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("gaps-") && name.ends_with("-2"), "{name}");
}

// The intent book and the judging mission.

fn batch() -> Vec<String> {
    vec!["cheap bus tickets".into(), "bus station phone".into()]
}

fn label(text: &str, intent: &str) -> Value {
    json!({"text": text, "intent": intent})
}

async fn call(tools: &IntentTools, name: &str, args: Value) -> (bool, Value) {
    let out = tools.call(name, args).await;
    (!out.is_error, out.content)
}

fn code(content: &Value) -> &str {
    content["errors"][0]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn labels_are_kept_and_finish_needs_every_text() {
    let tools = IntentTools::new(&batch());
    let (ok, c) = call(
        &tools,
        "label_intents",
        json!({"labels": [label("Cheap bus tickets", "commercial")]}),
    )
    .await;
    assert!(ok, "{c}");
    let (ok, c) = call(&tools, "finish", json!({})).await;
    assert!(!ok);
    assert_eq!(code(&c), "UNLABELED");
    assert!(!tools.finished());
    let (ok, _) = call(
        &tools,
        "label_intents",
        json!({"labels": [label("bus station phone", "navigational")]}),
    )
    .await;
    assert!(ok);
    let (ok, _) = call(&tools, "finish", json!({})).await;
    assert!(ok);
    assert!(tools.finished());
    assert_eq!(
        tools.labels().get("bus station phone"),
        Some(&SearchIntent::Navigational)
    );
}

#[tokio::test]
async fn a_failed_label_call_changes_nothing() {
    let tools = IntentTools::new(&batch());
    let both = json!({"labels": [label("cheap bus tickets", "commercial"), label("bus jobs", "informational")]});
    let (ok, c) = call(&tools, "label_intents", both).await;
    assert!(!ok);
    assert_eq!(code(&c), "UNKNOWN_TEXT");
    assert!(
        tools.labels().is_empty(),
        "the known text was not kept either"
    );
    let (ok, c) = call(&tools, "label_intents", json!({"labels": []})).await;
    assert!(!ok);
    assert_eq!(code(&c), "EMPTY");
    let bad = json!({"labels": [label("cheap bus tickets", "maybe")]});
    let (ok, c) = call(&tools, "label_intents", bad).await;
    assert!(!ok);
    assert_eq!(code(&c), "ARGS");
    let (ok, c) = call(&tools, "finish", json!({"done": true})).await;
    assert!(!ok);
    assert_eq!(code(&c), "ARGS");
    let (ok, c) = call(&tools, "write_business", json!({})).await;
    assert!(!ok);
    assert_eq!(code(&c), "UNKNOWN_TOOL");
    assert!(tools.labels().is_empty());
}

#[test]
fn intent_tool_schemas_are_portable() {
    for spec in IntentTools::new(&batch()).specs() {
        let bad = non_portable_keywords(&spec.input_schema);
        assert!(bad.is_empty(), "{}: {bad:?}", spec.name);
    }
}

#[test]
fn the_book_reads_back_and_a_missing_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.json");
    assert_eq!(IntentBook::load(&path).unwrap(), IntentBook::default());
    book().save(&path).unwrap();
    assert!(
        !dir.path().join("book.json.tmp").exists(),
        "the temporary file is renamed over the book"
    );
    let back = IntentBook::load(&path).unwrap();
    assert_eq!(
        back.get("Central Station  PHONE"),
        Some(SearchIntent::Navigational)
    );
    assert!(!back.counts("central station phone"));
    assert!(back.counts("anything else"));
    std::fs::write(&path, "not json").unwrap();
    assert!(
        IntentBook::load(&path).is_err(),
        "never overwrite a broken book"
    );
}

/// A save that fails before the rename leaves the previous book as it was.
#[test]
fn a_failed_save_keeps_the_previous_book() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.json");
    book().save(&path).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    std::fs::create_dir(dir.path().join("book.json.tmp")).unwrap();
    assert!(IntentBook::default().save(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn the_mission_lists_the_texts_and_the_business() {
    let b = &input().business;
    let m = mission(2, b, &batch());
    assert_eq!(m.id, "gaps:intent-2");
    assert!(m.user.contains("\"bus station phone\""), "{}", m.user);
    assert!(m.user.contains(&b.name));
    assert!(m.system.contains("`navigational`"));
    assert!(estimate_tokens(&batch(), b) > 0);
}

fn resp(calls: Vec<(&str, Value)>) -> Value {
    let calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(i, (n, a))| json!({"id": format!("c{i}"), "name": n, "arguments": a}))
        .collect();
    json!({"text": null, "tool_calls": calls, "usage": {"input_tokens": 100, "output_tokens": 20, "cost_usd": null}})
}

fn config() -> JudgeConfig {
    JudgeConfig {
        max_turns: 5,
        mission_timeout: std::time::Duration::from_secs(10),
        max_tokens: 0,
        mission_retries: 0,
        transcripts: None,
    }
}

#[tokio::test]
async fn judge_runs_one_mission_per_batch() {
    let missions = json!({
        "gaps:intent-1": [resp(vec![
            ("label_intents", json!({"labels": [label("cheap bus tickets", "commercial"), label("bus station phone", "navigational")]})),
            ("finish", json!({})),
        ])],
    });
    let driver =
        Arc::new(ScriptedDriver::from_json(&json!({"missions": missions}).to_string()).unwrap());
    let (events, _rx) = EventSink::channel();
    let judged = judge(
        &batch(),
        &input().business,
        driver,
        &events,
        &config(),
        &mut |_| {},
    )
    .await;
    assert_eq!(judged.failed_batches, 0);
    assert_eq!(judged.labels.len(), 2);
    assert_eq!(judged.usage.input_tokens, 100);
}

#[tokio::test]
async fn judge_keeps_and_hands_over_the_labels_of_a_failed_batch() {
    let partial = json!({
        "gaps:intent-1": [resp(vec![
            ("label_intents", json!({"labels": [label("cheap bus tickets", "commercial")]})),
        ])],
    });
    let driver =
        Arc::new(ScriptedDriver::from_json(&json!({"missions": partial}).to_string()).unwrap());
    let (events, _rx) = EventSink::channel();
    let mut seen = Vec::new();
    let judged = judge(
        &batch(),
        &input().business,
        driver,
        &events,
        &config(),
        &mut |l| seen.push(l.len()),
    )
    .await;
    assert_eq!(
        seen,
        vec![1],
        "a failed batch hands over what it labeled, to be saved"
    );
    assert_eq!(judged.failed_batches, 1);
    assert_eq!(
        judged.labels.get("cheap bus tickets"),
        Some(&SearchIntent::Commercial),
        "what a failed batch labeled is kept"
    );
}
