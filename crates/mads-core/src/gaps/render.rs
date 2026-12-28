//! `gaps.md` for the person who decides, `gaps.toml` for the approvals.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description};

use super::{GapPath, Gaps, LIST_ROWS, LooseTerm, ProductGap, SuggestedCampaign, demand::weak_ctr};
use crate::perf::{AD_GAP_PCT, Metrics};

pub const GAPS_MD: &str = "gaps.md";
pub const GAPS_TOML: &str = "gaps.toml";

#[derive(Serialize, Deserialize)]
struct GapsFile {
    campaign: Vec<SuggestedCampaign>,
}

/// The campaigns of a `gaps.toml`, as `mads gaps` wrote it or as the advertiser edited it.
pub fn read_toml(text: &str) -> Result<Vec<SuggestedCampaign>, toml::de::Error> {
    toml::from_str::<GapsFile>(text).map(|f| f.campaign)
}

/// The suggested campaigns, each product with `approved = false`.
pub fn render_toml(gaps: &Gaps) -> Result<String, toml::ser::Error> {
    let body = toml::to_string(&GapsFile {
        campaign: gaps.campaigns.clone(),
    })?;
    Ok(format!(
        "# Written by `mads gaps`. Set approved = true on each product to build, and edit as you\n\
         # like. Nothing builds them yet: a later `mads generate --alongside` will build only the\n\
         # approved products, in new campaigns.\n\
         # keywords are phrase match. live_negative is a suggestion for the live campaigns: it is\n\
         # never exported.\n\n{body}"
    ))
}

pub fn render_md(gaps: &Gaps) -> String {
    let mut out = vec![
        "# Gaps".to_string(),
        String::new(),
        "Catalog products people search for that no keyword of the account reaches. Nothing was \
         created: set `approved = true` in `gaps.toml` on the products to build."
            .to_string(),
        String::new(),
    ];
    out.extend(reading(gaps));
    out.extend(campaigns(gaps));
    out.extend(covered_weak(gaps));
    out.extend(watch(&gaps.products));
    out.extend(loose(
        "Searches no product matches",
        "Add an alias to the product they are about, or the product to the catalog.",
        &gaps.unmatched,
    ));
    out.extend(loose(
        "Searches shared between products",
        "They name each product as much as the others, so their clicks are divided equally. \
         They are not seeds.",
        &gaps.split,
    ));
    let silent = gaps.products.iter().filter(|p| p.terms.is_empty()).count();
    out.push(format!(
        "{silent} of {} products had no search in the reports.",
        gaps.products.len()
    ));
    out.join("\n") + "\n"
}

/// The reports, the bars and what was judged.
fn reading(gaps: &Gaps) -> Vec<String> {
    let b = &gaps.bars;
    let rule = if b.groups_with_clicks < super::QUARTILE_MIN_GROUPS {
        "the smallest"
    } else {
        "the first quartile"
    };
    let mut out = vec!["## How this account was read".to_string(), String::new()];
    if let Some(w) = &gaps.window {
        out.push(format!(
            "- Reports: {} to {} ({} days).",
            w.start, w.end, w.days
        ));
    }
    if gaps.mixed_windows {
        out.push(
            "- **The reports cover different periods**: their numbers do not add up. Export them \
             again for the same dates."
                .to_string(),
        );
    }
    for file in &gaps.unknown_files {
        out.push(format!("- Not read, not a known report: {file}."));
    }
    out.push(format!(
        "- Demand: {} open clicks, {rule} of the {} ad groups with clicks.",
        b.demand_clicks, b.groups_with_clicks
    ));
    out.push(format!(
        "- A CTR is judged from {} impressions, and is weak {AD_GAP_PCT}% or more under the \
         reference: {}.",
        b.judge_impressions,
        pct(b.reference_ctr_pct)
    ));
    out.extend(intent_lines(gaps));
    out.push(
        "- Performance Max does not show its searches in the search terms report, so the demand \
         it serves is not here."
            .to_string(),
    );
    out.push(String::new());
    out
}

fn intent_lines(gaps: &Gaps) -> Vec<String> {
    let other: u64 = gaps.products.iter().map(|p| p.other_intent_clicks).sum();
    let mut out = vec![format!(
        "- Searches judged navigational or informational, left out: {other} clicks."
    )];
    if gaps.unjudged > 0 {
        out.push(format!(
            "- Not judged, counted as commercial: {} searches and keywords.",
            gaps.unjudged
        ));
    }
    out
}

fn campaigns(gaps: &Gaps) -> Vec<String> {
    let mut out = vec!["## Suggested campaigns".to_string(), String::new()];
    if gaps.campaigns.is_empty() {
        out.push("None: no product has enough open demand.".to_string());
        out.push(String::new());
    }
    for c in &gaps.campaigns {
        out.extend(campaign(c, gaps));
    }
    out
}

fn campaign(c: &SuggestedCampaign, gaps: &Gaps) -> Vec<String> {
    let mut out = vec![
        format!("### {}", c.name),
        String::new(),
        TABLE_HEAD.to_string(),
        TABLE_RULE.to_string(),
    ];
    let rows = c
        .product
        .iter()
        .filter_map(|s| gaps.products.iter().find(|p| p.id == s.id));
    for p in rows.take(LIST_ROWS) {
        out.push(row(p, gaps.bars.reference_ctr_pct));
    }
    out.push(String::new());
    if c.product.len() > LIST_ROWS {
        out.push(format!(
            "And {} more products, all in `gaps.toml`.",
            c.product.len() - LIST_ROWS
        ));
    }
    let seeds: usize = c.product.iter().map(|p| p.keywords.len()).sum();
    out.push(format!("Seed keywords from the real searches: {seeds}."));
    for n in &c.live_negative {
        out.push(format!(
            "- Suggested exact negatives for **{}**: {}.",
            n.campaign,
            n.keywords.join(", ")
        ));
    }
    out.push(String::new());
    out
}

const TABLE_HEAD: &str = "| Product | Open clicks | Impressions | CTR | Cost | Conversions | Covered clicks | Served by | Priority |";
const TABLE_RULE: &str = "|---|---:|---:|---:|---:|---:|---:|---|---|";

fn row(p: &ProductGap, reference: Option<f64>) -> String {
    let mut served: Vec<&str> = Vec::new();
    for c in p
        .terms
        .iter()
        .filter(|t| t.open())
        .flat_map(|t| &t.campaigns)
    {
        if !served.contains(&c.as_str()) {
            served.push(c);
        }
    }
    let m = &p.open;
    format!(
        "| {} | {} | {} | {} | {:.2} | {:.2} | {} | {} | {} |",
        cell(&p.name),
        m.clicks,
        m.impressions,
        ctr(m, reference),
        m.cost,
        m.conversions,
        p.covered.clicks,
        cell(&served.join(", ")),
        if p.weak_ctr { "high" } else { "normal" }
    )
}

/// A `|` inside a Markdown table cell ends the cell, so it is escaped, and a backslash first so
/// that a name ending in one does not cancel the escape. A line break would end the row.
pub(crate) fn cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

fn ctr(m: &Metrics, reference: Option<f64>) -> String {
    match reference {
        Some(r) => format!("{} (ref. {})", pct(m.ctr_pct), pct(Some(r))),
        None => pct(m.ctr_pct),
    }
}

/// Products a keyword covers whose covered searches get a weak CTR: work for `mads optimize`.
fn covered_weak(gaps: &Gaps) -> Vec<String> {
    let weak: Vec<&ProductGap> = gaps
        .products
        .iter()
        .filter(|p| p.path == GapPath::Covered && weak_ctr(&p.covered, &gaps.bars))
        .collect();
    if weak.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        "## Covered, with a weak CTR".to_string(),
        String::new(),
        "A keyword already reaches these searches, so a new campaign would repeat it. Run \
         `mads optimize` on the campaign that owns them."
            .to_string(),
        String::new(),
    ];
    for p in weak.iter().take(LIST_ROWS) {
        let owner = p.owners.first().map_or(String::new(), |o| {
            format!(
                ", keyword \"{}\" in {} / {}",
                o.keyword, o.campaign, o.ad_group
            )
        });
        out.push(format!(
            "- {}: CTR {}{owner}.",
            p.name,
            pct(p.covered.ctr_pct)
        ));
    }
    out.push(String::new());
    out
}

fn watch(products: &[ProductGap]) -> Vec<String> {
    let mut list: Vec<&ProductGap> = products
        .iter()
        .filter(|p| p.path == GapPath::Watch && p.open.clicks > 0)
        .collect();
    if list.is_empty() {
        return Vec::new();
    }
    list.sort_by_key(|p| std::cmp::Reverse(p.open.clicks));
    let mut out = vec![
        "## Watch".to_string(),
        String::new(),
        "No keyword names these, and their open demand is under the bar for now.".to_string(),
        String::new(),
    ];
    for p in list.iter().take(LIST_ROWS) {
        out.push(format!("- {}: {} open clicks.", p.name, p.open.clicks));
    }
    if list.len() > LIST_ROWS {
        out.push(format!("- And {} more.", list.len() - LIST_ROWS));
    }
    out.push(String::new());
    out
}

fn loose(title: &str, advice: &str, terms: &[LooseTerm]) -> Vec<String> {
    if terms.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        format!("## {title}"),
        String::new(),
        advice.to_string(),
        String::new(),
    ];
    for t in terms {
        let between = match t.products.as_slice() {
            [] => String::new(),
            ps => format!(" ({})", ps.join(", ")),
        };
        out.push(format!(
            "- \"{}\": {} clicks, in {}{between}.",
            t.term.text,
            t.term.metrics.clicks,
            t.term.campaigns.join(", ")
        ));
    }
    out.push(String::new());
    out
}

fn pct(v: Option<f64>) -> String {
    v.map_or("n/a".to_string(), |v| format!("{v:.2}%"))
}

/// A new `gaps-<date>` folder of `out`, numbered when that day has one. UTC, like run folders.
pub fn new_folder(out: &Path) -> io::Result<PathBuf> {
    let fmt = format_description::parse_borrowed::<2>("[year]-[month]-[day]")
        .map_err(io::Error::other)?;
    let day = OffsetDateTime::now_utc()
        .format(&fmt)
        .map_err(io::Error::other)?;
    std::fs::create_dir_all(out)?;
    let mut dir = out.join(format!("gaps-{day}"));
    let mut n = 2;
    while dir.exists() {
        dir = out.join(format!("gaps-{day}-{n}"));
        n += 1;
    }
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

/// Writes `gaps.md` and `gaps.toml` into `dir`.
pub fn write(dir: &Path, gaps: &Gaps) -> io::Result<()> {
    let toml = render_toml(gaps).map_err(io::Error::other)?;
    std::fs::write(dir.join(GAPS_MD), render_md(gaps))?;
    std::fs::write(dir.join(GAPS_TOML), toml)
}
