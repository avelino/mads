//! The `new_campaign` products grouped by catalog category into the blocks of `gaps.toml`.

use std::collections::BTreeSet;

use super::{
    GapPath, LiveNegative, Priority, ProductGap, SEEDS_PER_PRODUCT, SuggestedCampaign,
    SuggestedProduct, TermDemand,
};
use crate::{google::normalize, input::slugify};

/// One campaign per category, the most open cost first, named apart from every live campaign.
/// Every product starts unapproved: the person picks which ones to build.
pub(super) fn campaigns(products: &[ProductGap], live: &[&str]) -> Vec<SuggestedCampaign> {
    let mut by_category: Vec<(String, Vec<&ProductGap>)> = Vec::new();
    for p in products.iter().filter(|p| p.path == GapPath::NewCampaign) {
        match by_category.iter_mut().find(|(c, _)| *c == p.category) {
            Some((_, ps)) => ps.push(p),
            None => by_category.push((p.category.clone(), vec![p])),
        }
    }
    for (_, ps) in &mut by_category {
        ps.sort_by(|a, b| b.open.cost.total_cmp(&a.open.cost));
    }
    by_category.sort_by(|(_, a), (_, b)| cost(b).total_cmp(&cost(a)));
    let mut taken = Taken {
        names: live.iter().map(|n| normalize(n)).collect(),
        slugs: BTreeSet::new(),
    };
    by_category
        .into_iter()
        .map(|(category, ps)| SuggestedCampaign {
            name: unique_name(&category, &mut taken),
            product: ps.iter().map(|p| product(p)).collect(),
            live_negative: live_negatives(&ps),
            category,
        })
        .collect()
}

fn cost(products: &[&ProductGap]) -> f64 {
    products.iter().map(|p| p.open.cost).sum()
}

/// Names already given: by `normalize` (the account's and the blocks'), and by `slugify` (the
/// blocks'), since the slug is the id of a campaign mission.
struct Taken {
    names: BTreeSet<String>,
    slugs: BTreeSet<String>,
}

impl Taken {
    /// Takes the name when neither its `normalize` nor its slug is taken yet.
    fn take(&mut self, name: &str) -> bool {
        let (key, slug) = (normalize(name), slugify(name));
        if self.names.contains(&key) || self.slugs.contains(&slug) {
            return false;
        }
        self.names.insert(key);
        self.slugs.insert(slug);
        true
    }
}

/// `Gaps: <category>`, with a number when the account or another block already has that name,
/// or another block its slug: a name the account has would make the Editor import edit the live
/// campaign, and two blocks with one slug would be refused by `generate --alongside`.
fn unique_name(category: &str, taken: &mut Taken) -> String {
    let base = match category.trim() {
        "" => "Gaps: catalog".to_string(),
        c => format!("Gaps: {c}"),
    };
    let mut name = base.clone();
    let mut n = 2;
    while !taken.take(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

fn product(p: &ProductGap) -> SuggestedProduct {
    SuggestedProduct {
        id: p.id.clone(),
        name: p.name.clone(),
        url: p.url.clone(),
        approved: false,
        priority: if p.weak_ctr {
            Priority::High
        } else {
            Priority::Normal
        },
        keywords: seeds(p).map(|t| t.text.clone()).collect(),
    }
}

/// Open searches with clicks that are the product's own: not shared with another product, not
/// about the brand, and not excluded by every campaign that served them. None is a live keyword:
/// a serving keyword with the same text reaches it, so it would not be open.
fn seeds(p: &ProductGap) -> impl Iterator<Item = &TermDemand> {
    p.terms
        .iter()
        .filter(|t| t.open() && !t.blocked && !t.split && !t.brand && t.metrics.clicks > 0)
        .take(SEEDS_PER_PRODUCT)
}

/// Each seed as an exact negative of the live campaigns that still serve it, so those searches
/// move to the new campaign instead of being served twice. A paused campaign, or one that
/// already excludes the search, gets nothing.
fn live_negatives(products: &[&ProductGap]) -> Vec<LiveNegative> {
    let mut out: Vec<LiveNegative> = Vec::new();
    for t in products.iter().flat_map(|p| seeds(p)) {
        for campaign in &t.negate_in {
            let at = match out.iter().position(|n| n.campaign == *campaign) {
                Some(i) => i,
                None => {
                    out.push(LiveNegative {
                        campaign: campaign.clone(),
                        keywords: Vec::new(),
                    });
                    out.len() - 1
                }
            };
            out[at].keywords.push(t.text.clone());
        }
    }
    out
}
