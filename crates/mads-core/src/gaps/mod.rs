//! `mads gaps`: the catalog products people search for that the live account does not reach
//! with a keyword of its own, each with a suggested path.
//!
//! Every search term of the account (`perf::account_detail`) is tied to a catalog product by its
//! name or aliases (`matcher`). A model may judge what each search and keyword is for (`intent`):
//! only commercial ones count, and a text it did not judge counts as commercial.
//!
//! A search is covered when an enabled keyword that names the same product, and that can serve
//! (its campaign and ad group are not paused), reaches it by its match type: exact is the same
//! text, phrase the keyword's words in order, broad all of them in any order. A product's open
//! demand is its commercial searches nothing covers. The product is:
//!
//! - `new_campaign` when its open clicks reach the demand bar: the first quartile of clicks per
//!   ad group of the keywords report, so the bar follows the size of the account (the smallest
//!   group when fewer than `QUARTILE_MIN_GROUPS` have clicks);
//! - `covered` when a keyword names it and what is left open is under the bar;
//! - `watch` otherwise.
//!
//! A product's open CTR is weak when it is `AD_GAP_PCT` or more under the CTR of the terms that
//! exact and phrase keywords reach, with impressions over the first quartile of impressions per
//! ad group. A weak CTR raises the priority, it does not decide the path.

mod demand;
pub mod intent;
mod matcher;
mod render;
mod suggest;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use demand::texts_to_judge;
pub use intent::{IntentBook, SearchIntent};
pub use matcher::{Hit, Matcher, name_words, text_words};
pub(crate) use render::cell;
pub use render::{GAPS_MD, GAPS_TOML, new_folder, read_toml, render_md, render_toml, write};

use crate::{
    input::{CatalogItem, Input},
    perf::{AccountDetail, KeywordPerf, Metrics, ReportKind, ReportedMatch, Window},
};

/// Below this many ad groups with clicks, a quartile is noise: the smallest group is the bar.
pub const QUARTILE_MIN_GROUPS: usize = 8;
/// Seed keywords per product, from its open searches with the most clicks.
pub const SEEDS_PER_PRODUCT: usize = 20;
/// Rows of each list in `gaps.md`, products of a suggested campaign included.
pub const LIST_ROWS: usize = 20;

#[derive(Debug, Error, PartialEq)]
pub enum GapsError {
    #[error(
        "mads gaps needs the keywords and the search terms reports; missing: {}. Export each as CSV \
         from Google Ads into the reports folder",
        .0.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>().join(", ")
    )]
    MissingReports(Vec<ReportKind>),
    #[error("mads gaps needs a catalog: set [catalog] file in business.toml")]
    NoCatalog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapPath {
    NewCampaign,
    Watch,
    Covered,
}

/// The bars every product is measured against, all taken from this account.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bars {
    /// Open clicks a product needs to be worth a campaign.
    pub demand_clicks: u64,
    /// Impressions a product needs for its CTR to be judged.
    pub judge_impressions: u64,
    /// Ad groups of the keywords report with clicks, the population of both bars.
    pub groups_with_clicks: usize,
    /// CTR of the terms exact and phrase keywords reach. `None` when no such term had impressions.
    pub reference_ctr_pct: Option<f64>,
}

/// An enabled keyword that names a product.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub campaign: String,
    pub ad_group: String,
    pub keyword: String,
    pub match_type: Option<ReportedMatch>,
}

/// One search term of a product, summed over the campaigns that served it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TermDemand {
    pub text: String,
    /// This product's share: the whole term, or an equal part of a split.
    pub metrics: Metrics,
    /// Campaigns that served it, in the order the reports name them.
    pub campaigns: Vec<String>,
    /// Excluded or blocked by a negative in every campaign that served it.
    pub blocked: bool,
    /// Live campaigns (not paused or removed) where some row of it was neither excluded nor
    /// blocked: the ones a negative would still change.
    pub negate_in: Vec<String>,
    /// What the model judged. `None` when it was not judged, which counts as commercial.
    pub intent: Option<SearchIntent>,
    /// The keyword that reaches it, when one does.
    pub covered_by: Option<String>,
    /// The term names other products as much as this one.
    pub split: bool,
    /// The term holds a brand term of the business.
    pub brand: bool,
}

impl TermDemand {
    /// Not covered, and commercial or not judged.
    pub fn open(&self) -> bool {
        self.covered_by.is_none() && commercial(self.intent)
    }
}

/// A text with no judgment counts as commercial.
pub fn commercial(intent: Option<SearchIntent>) -> bool {
    !matches!(
        intent,
        Some(SearchIntent::Navigational | SearchIntent::Informational)
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProductGap {
    pub id: String,
    pub name: String,
    pub category: String,
    pub url: String,
    pub path: GapPath,
    /// Commercial searches no keyword reaches.
    pub open: Metrics,
    /// Commercial searches a keyword reaches.
    pub covered: Metrics,
    /// Clicks of the searches judged navigational or informational.
    pub other_intent_clicks: u64,
    /// CTR of the open searches `AD_GAP_PCT` or more under the reference, with enough impressions.
    pub weak_ctr: bool,
    /// Enabled commercial keywords that name it.
    pub owners: Vec<Owner>,
    /// Most clicks first.
    pub terms: Vec<TermDemand>,
}

/// A term that no product, or several products, match.
#[derive(Debug, Clone, PartialEq)]
pub struct LooseTerm {
    pub term: TermDemand,
    /// For a split term, the products it names.
    pub products: Vec<String>,
}

/// What `mads gaps` found. `campaigns` is what `gaps.toml` holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Gaps {
    pub bars: Bars,
    pub window: Option<Window>,
    pub mixed_windows: bool,
    /// Every catalog product, in catalog order.
    pub products: Vec<ProductGap>,
    pub campaigns: Vec<SuggestedCampaign>,
    /// Commercial terms with clicks that no product matches, brand terms left out.
    pub unmatched: Vec<LooseTerm>,
    /// Terms whose clicks were divided between products.
    pub split: Vec<LooseTerm>,
    /// Texts tied to a product that the model did not judge: they counted as commercial.
    pub unjudged: usize,
    /// Files of the reports folder that are not a known report, with the reason.
    pub unknown_files: Vec<String>,
}

/// One block of `gaps.toml`: the open products of one catalog category, for a new campaign.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedCampaign {
    pub name: String,
    pub category: String,
    /// Most open cost first.
    pub product: Vec<SuggestedProduct>,
    /// Exact negatives for the live campaigns that serve these searches today. Never exported.
    #[serde(default)]
    pub live_negative: Vec<LiveNegative>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedProduct {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Set to true to mark this product for building, once `mads generate --alongside` exists.
    pub approved: bool,
    pub priority: Priority,
    /// Phrase match keywords from the product's open searches.
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// The CTR the account gets on these searches is weak.
    High,
    Normal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveNegative {
    pub campaign: String,
    pub keywords: Vec<String>,
}

/// Every search term of `detail` summed per catalog product, by catalog index. A search that names
/// several products gives each an equal share, as in `find_gaps`. Intent is not read.
pub fn demand_by_product(detail: &AccountDetail, catalog: &[CatalogItem]) -> Vec<Metrics> {
    let matcher = Matcher::new(catalog);
    let tied = demand::tie_terms(detail, &matcher, &IntentBook::default(), &[]);
    let mut out = vec![Metrics::default(); catalog.len()];
    for (sum, terms) in out.iter_mut().zip(&tied.by_product) {
        for t in terms {
            sum.add(&t.metrics);
        }
    }
    out
}

/// The keywords that can serve, as `mads gaps` reads its owners, with their campaign.
pub fn serving_keywords(detail: &AccountDetail) -> Vec<(&str, &KeywordPerf)> {
    demand::serving_keywords(detail)
        .map(|(c, _, k)| (c.name.as_str(), k))
        .collect()
}

/// The reports and the catalog `mads gaps` cannot work without.
pub fn check(input: &Input, detail: &AccountDetail) -> Result<(), GapsError> {
    if !detail.missing.is_empty() {
        return Err(GapsError::MissingReports(detail.missing.clone()));
    }
    if input.catalog.is_empty() {
        return Err(GapsError::NoCatalog);
    }
    Ok(())
}

/// The gaps of the live account in `detail`, against the catalog of `input`, with the intents
/// the book knows.
pub fn find_gaps(
    input: &Input,
    detail: &AccountDetail,
    book: &IntentBook,
) -> Result<Gaps, GapsError> {
    check(input, detail)?;
    let matcher = Matcher::new(&input.catalog);
    let bars = demand::bars(detail);
    let owners = demand::owners(detail, &matcher, book, input.catalog.len());
    let tied = demand::tie_terms(detail, &matcher, book, &input.business.brand_terms);
    let unjudged = demand::unjudged(detail, &matcher, book);
    let products = demand::products(input, &tied, owners, &bars);
    let live: Vec<&str> = detail.campaigns().iter().map(|c| c.name.as_str()).collect();
    Ok(Gaps {
        campaigns: suggest::campaigns(&products, &live),
        unmatched: demand::loose(&tied.unmatched, &products),
        split: demand::loose(&tied.split, &products),
        bars,
        window: detail.window.clone(),
        mixed_windows: detail.mixed_windows,
        products,
        unjudged,
        unknown_files: detail.unknown_files.clone(),
    })
}
