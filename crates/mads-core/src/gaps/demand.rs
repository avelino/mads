//! Search terms tied to products, the keywords that reach them, and the bars of the account.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Bars, GapPath, Hit, IntentBook, LIST_ROWS, LooseTerm, Matcher, Owner, ProductGap,
    QUARTILE_MIN_GROUPS, TermDemand, commercial,
};
use crate::{
    google::contains_word_sequence,
    input::{Input, fold},
    perf::{
        AD_GAP_PCT, AccountDetail, AdGroupPerf, CampaignPerf, KeywordPerf, LiveStatus, Metrics,
        ReportedMatch, TermPerf, TermState, match_type,
    },
};

/// The terms of each product, and the ones that no product or several products match.
pub(super) struct Tied {
    pub by_product: Vec<Vec<TermDemand>>,
    pub unmatched: Vec<(TermDemand, Vec<usize>)>,
    pub split: Vec<(TermDemand, Vec<usize>)>,
}

/// Both bars come from the ad groups of the keywords report that had clicks.
pub(super) fn bars(detail: &AccountDetail) -> Bars {
    let groups: Vec<Metrics> = detail
        .campaigns()
        .iter()
        .flat_map(|c| &c.ad_groups)
        .filter(|g| !g.keywords.is_empty())
        .map(|g| sum(g.keywords.iter().map(|k| &k.metrics)))
        .filter(|m| m.clicks > 0)
        .collect();
    Bars {
        demand_clicks: first_quartile(groups.iter().map(|m| m.clicks).collect()),
        judge_impressions: first_quartile(groups.iter().map(|m| m.impressions).collect()),
        groups_with_clicks: groups.len(),
        reference_ctr_pct: reference_ctr(detail),
    }
}

/// The first quartile by nearest rank, or the smallest value below `QUARTILE_MIN_GROUPS` values.
pub(super) fn first_quartile(mut values: Vec<u64>) -> u64 {
    values.sort_unstable();
    match values.len() {
        0 => 0,
        n if n < QUARTILE_MIN_GROUPS => values[0],
        n => values[n.div_ceil(4) - 1],
    }
}

/// CTR of the terms that exact and phrase keywords reach: what a dedicated keyword gets here.
fn reference_ctr(detail: &AccountDetail) -> Option<f64> {
    let targeted = all_rows(detail).filter(|(_, t)| {
        matches!(
            match_type(&t.match_type),
            Some(ReportedMatch::Exact | ReportedMatch::Phrase)
        )
    });
    sum(targeted.map(|(_, t)| &t.metrics)).ctr_pct
}

fn all_rows(detail: &AccountDetail) -> impl Iterator<Item = (&CampaignPerf, &TermPerf)> {
    detail.campaigns().iter().flat_map(|c| {
        c.ad_groups
            .iter()
            .flat_map(move |g| g.search_terms.iter().map(move |t| (c, t)))
    })
}

/// Every search term once, summed over the campaigns and ad groups that served it. It is blocked
/// only when every one of them excluded it: one campaign's negative does not make it a bad seed.
fn all_terms(detail: &AccountDetail) -> Vec<TermDemand> {
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let mut out: Vec<(TermDemand, bool)> = Vec::new();
    for (c, t) in all_rows(detail) {
        let i = *at.entry(t.text.clone()).or_insert_with(|| {
            let first = TermDemand {
                text: t.text.clone(),
                ..Default::default()
            };
            out.push((first, true));
            out.len() - 1
        });
        let (d, blocked) = &mut out[i];
        d.metrics.add(&t.metrics);
        if !d.campaigns.contains(&c.name) {
            d.campaigns.push(c.name.clone());
        }
        let stopped = matches!(t.state, TermState::Excluded | TermState::Negative);
        *blocked &= stopped;
        if !stopped && campaign_serves(c) && !d.negate_in.contains(&c.name) {
            d.negate_in.push(c.name.clone());
        }
    }
    out.into_iter()
        .map(|(mut d, blocked)| {
            d.blocked = blocked;
            d
        })
        .collect()
}

pub(super) fn tie_terms(
    detail: &AccountDetail,
    matcher: &Matcher,
    book: &IntentBook,
    brand_terms: &[String],
) -> Tied {
    let brands: Vec<String> = brand_terms.iter().map(|b| fold(b)).collect();
    let mut tied = Tied {
        by_product: Vec::new(),
        unmatched: Vec::new(),
        split: Vec::new(),
    };
    for mut term in all_terms(detail) {
        term.intent = book.get(&term.text);
        let text = fold(&term.text);
        term.brand = brands.iter().any(|b| contains_word_sequence(&text, b));
        match matcher.hit(&term.text) {
            Hit::Product(p) => push(&mut tied.by_product, p, term),
            Hit::Split(ps) => split(&mut tied, term, ps),
            Hit::None if commercial(term.intent) && !term.brand => {
                tied.unmatched.push((term, Vec::new()))
            }
            Hit::None => {}
        }
    }
    tied
}

fn push(by_product: &mut Vec<Vec<TermDemand>>, p: usize, term: TermDemand) {
    if by_product.len() <= p {
        by_product.resize_with(p + 1, Vec::new);
    }
    by_product[p].push(term);
}

/// Each product gets an equal share of the term. Clicks and impressions are whole numbers, so the
/// remainder goes to the first products: the shares add up to the term.
fn split(tied: &mut Tied, term: TermDemand, products: Vec<usize>) {
    let n = products.len() as u64;
    for (i, p) in products.iter().enumerate() {
        let i = i as u64;
        let m = &term.metrics;
        let part = |whole: u64| whole / n + u64::from(i < whole % n);
        let mut share = Metrics {
            impressions: part(m.impressions),
            clicks: part(m.clicks),
            cost: m.cost / n as f64,
            conversions: m.conversions / n as f64,
            conversion_value: m.conversion_value / n as f64,
            ..Default::default()
        };
        share.derive();
        let mut t = term.clone();
        t.metrics = share;
        t.split = true;
        push(&mut tied.by_product, *p, t);
    }
    tied.split.push((term, products));
}

/// Keywords that can serve: not paused or removed, nor in a paused or removed ad group or
/// campaign by any column the reports give. A status no column gives counts as enabled.
/// Not paused or removed by the campaigns report, and not a campaign whose every keyword the
/// keywords report shows stopped (its plain Status says the campaign is paused).
fn campaign_serves(c: &CampaignPerf) -> bool {
    let keywords: Vec<&KeywordPerf> = c.ad_groups.iter().flat_map(|g| &g.keywords).collect();
    let all_stopped = !keywords.is_empty()
        && keywords
            .iter()
            .all(|k| k.not_serving || !serves(k.live_status));
    serves(c.live_status) && !all_stopped
}

/// Not paused or removed. No status counts as serving.
fn serves(status: Option<LiveStatus>) -> bool {
    !matches!(status, Some(LiveStatus::Paused | LiveStatus::Removed))
}

pub(super) fn serving_keywords(
    detail: &AccountDetail,
) -> impl Iterator<Item = (&CampaignPerf, &AdGroupPerf, &KeywordPerf)> {
    let live = serves;
    detail
        .campaigns()
        .iter()
        .filter(move |c| live(c.live_status))
        .flat_map(move |c| {
            c.ad_groups
                .iter()
                .filter(move |g| live(g.live_status))
                .flat_map(move |g| g.keywords.iter().map(move |k| (c, g, k)))
        })
        .filter(move |(_, _, k)| live(k.live_status) && !k.not_serving)
}

/// The commercial keywords that name each product, by its name or an alias. A keyword that
/// names several products names each of them.
pub(super) fn owners(
    detail: &AccountDetail,
    matcher: &Matcher,
    book: &IntentBook,
    products: usize,
) -> Vec<Vec<Owner>> {
    let mut owners = vec![Vec::new(); products];
    for (c, g, k) in serving_keywords(detail).filter(|(_, _, k)| book.counts(&k.text)) {
        let named = match matcher.hit(&k.text) {
            Hit::None => continue,
            Hit::Product(p) => vec![p],
            Hit::Split(ps) => ps,
        };
        for p in named {
            owners[p].push(Owner {
                campaign: c.name.clone(),
                ad_group: g.name.clone(),
                keyword: k.text.clone(),
                match_type: k.match_type,
            });
        }
    }
    owners
}

/// Exact reaches the same text, phrase the keyword's words in order, broad (or an unknown match
/// type) all of its words in any order. Close variants are not modeled.
pub(super) fn reaches(owner: &Owner, term: &str) -> bool {
    let (t, k) = (fold(term), fold(&owner.keyword));
    match owner.match_type {
        Some(ReportedMatch::Exact) => t == k,
        Some(ReportedMatch::Phrase) => contains_word_sequence(&t, &k),
        _ => {
            let words: BTreeSet<&str> = t.split_whitespace().collect();
            k.split_whitespace().all(|w| words.contains(w))
        }
    }
}

/// Texts tied to a product that the book does not know, with their clicks, most clicks first:
/// searches with clicks, and the serving keywords that would cover something.
fn candidates(detail: &AccountDetail, matcher: &Matcher, book: &IntentBook) -> Vec<(String, u64)> {
    let mut best: BTreeMap<String, u64> = BTreeMap::new();
    let mut note = |text: &str, clicks: u64| {
        if book.get(text).is_none() && matcher.hit(text) != Hit::None {
            let c = best.entry(text.to_string()).or_insert(0);
            *c = (*c).max(clicks);
        }
    };
    for t in all_terms(detail).iter().filter(|t| t.metrics.clicks > 0) {
        note(&t.text, t.metrics.clicks);
    }
    for (_, _, k) in serving_keywords(detail) {
        note(&k.text, k.metrics.clicks);
    }
    let mut out: Vec<(String, u64)> = best.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

/// What a model should judge, the most clicked first, at most `max`.
pub fn texts_to_judge(
    input: &Input,
    detail: &AccountDetail,
    book: &IntentBook,
    max: usize,
) -> Vec<String> {
    let matcher = Matcher::new(&input.catalog);
    let mut texts = candidates(detail, &matcher, book);
    texts.truncate(max);
    texts.into_iter().map(|(t, _)| t).collect()
}

pub(super) fn unjudged(detail: &AccountDetail, matcher: &Matcher, book: &IntentBook) -> usize {
    candidates(detail, matcher, book).len()
}

pub(super) fn products(
    input: &Input,
    tied: &Tied,
    owners: Vec<Vec<Owner>>,
    bars: &Bars,
) -> Vec<ProductGap> {
    input
        .catalog
        .iter()
        .enumerate()
        .zip(owners)
        .map(|((i, item), owners)| {
            let terms = covered_terms(tied.by_product.get(i), &owners);
            let open = sum(terms.iter().filter(|t| t.open()).map(|t| &t.metrics));
            let covered = terms
                .iter()
                .filter(|t| commercial(t.intent) && t.covered_by.is_some());
            ProductGap {
                id: item.id.clone(),
                name: item.name.clone(),
                category: item.category.clone(),
                url: item.url.clone(),
                path: path(&owners, &open, bars),
                weak_ctr: weak_ctr(&open, bars),
                covered: sum(covered.map(|t| &t.metrics)),
                other_intent_clicks: terms
                    .iter()
                    .filter(|t| !commercial(t.intent))
                    .map(|t| t.metrics.clicks)
                    .sum(),
                open,
                owners,
                terms,
            }
        })
        .collect()
}

/// The product's terms with the keyword that reaches each, most clicks first.
fn covered_terms(terms: Option<&Vec<TermDemand>>, owners: &[Owner]) -> Vec<TermDemand> {
    let mut terms = terms.cloned().unwrap_or_default();
    for t in &mut terms {
        t.covered_by = owners
            .iter()
            .find(|o| reaches(o, &t.text))
            .map(|o| o.keyword.clone());
    }
    terms.sort_by(by_demand);
    terms
}

fn path(owners: &[Owner], open: &Metrics, bars: &Bars) -> GapPath {
    if bars.demand_clicks > 0 && open.clicks >= bars.demand_clicks {
        GapPath::NewCampaign
    } else if !owners.is_empty() {
        GapPath::Covered
    } else {
        GapPath::Watch
    }
}

pub(super) fn weak_ctr(m: &Metrics, bars: &Bars) -> bool {
    let judged = bars.judge_impressions > 0 && m.impressions >= bars.judge_impressions;
    let bar = bars
        .reference_ctr_pct
        .map(|r| r * f64::from(100 - AD_GAP_PCT) / 100.0);
    judged && matches!((m.ctr_pct, bar), (Some(ctr), Some(bar)) if ctr <= bar)
}

/// Terms with clicks, most clicks first, at most `LIST_ROWS`, with the names of their products.
pub(super) fn loose(terms: &[(TermDemand, Vec<usize>)], products: &[ProductGap]) -> Vec<LooseTerm> {
    let mut kept: Vec<&(TermDemand, Vec<usize>)> =
        terms.iter().filter(|(t, _)| t.metrics.clicks > 0).collect();
    kept.sort_by(|(a, _), (b, _)| by_demand(a, b));
    kept.into_iter()
        .take(LIST_ROWS)
        .map(|(term, ps)| LooseTerm {
            term: term.clone(),
            products: ps
                .iter()
                .filter_map(|p| products.get(*p))
                .map(|p| p.name.clone())
                .collect(),
        })
        .collect()
}

fn by_demand(a: &TermDemand, b: &TermDemand) -> std::cmp::Ordering {
    b.metrics
        .clicks
        .cmp(&a.metrics.clicks)
        .then(b.metrics.cost.total_cmp(&a.metrics.cost))
        .then(a.text.cmp(&b.text))
}

fn sum<'a>(metrics: impl Iterator<Item = &'a Metrics>) -> Metrics {
    let mut total = Metrics::default();
    for m in metrics {
        total.add(m);
    }
    total
}
