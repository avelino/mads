//! Keywords and search terms of every campaign the reports name, in a run or not: what
//! `mads gaps` reads to tell which searches the live account serves and how.
//!
//! The digest keeps the detail of the run's campaigns only and totals for the others, since that
//! is all the agents need. This reader gives every campaign the same detail by handing the digest
//! an account with every campaign the reports name and no plan in it. Nothing here is stored in
//! `workspace.json` or shown to an agent: a search terms report of a large account runs to tens
//! of thousands of rows.

use std::collections::BTreeSet;

use super::{
    digest::{ReportInput, digest},
    model::CampaignPerf,
    table::{CAMPAIGN, ReportKind},
};
use crate::google::{Account, BidStrategy, Campaign, Cents, Intent, normalize};

/// The reports `mads gaps` cannot work without: who targets a search, and what people searched.
pub const DETAIL_REPORTS: [ReportKind; 2] = [ReportKind::Keywords, ReportKind::SearchTerms];

/// Every campaign of the reports with its ad groups, keywords and search terms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccountDetail {
    /// In the order the reports first name them.
    pub campaigns: Vec<CampaignPerf>,
    /// Of `DETAIL_REPORTS`, the ones no file was.
    pub missing: Vec<ReportKind>,
    /// Files that are not a known report, with the reason.
    pub unknown_files: Vec<String>,
}

impl AccountDetail {
    /// The campaign of that name, compared with `normalize`.
    pub fn campaign(&self, name: &str) -> Option<&CampaignPerf> {
        let key = normalize(name);
        self.campaigns.iter().find(|c| normalize(&c.name) == key)
    }
}

/// With no plan to compare, a search term's state comes from the report's Added/Excluded
/// column, and a keyword's from its own status.
pub fn account_detail(files: &[ReportInput]) -> AccountDetail {
    let account = Account {
        brand_kit: None,
        campaigns: campaign_names(files).into_iter().map(bare).collect(),
    };
    let p = digest(files, &account);
    let read: Vec<ReportKind> = p.reports.iter().map(|r| r.kind).collect();
    AccountDetail {
        campaigns: p.campaigns,
        missing: DETAIL_REPORTS
            .into_iter()
            .filter(|k| !read.contains(k))
            .collect(),
        unknown_files: p.unknown_files,
    }
}

/// Campaign names of every report, once each after `normalize`, as first written.
fn campaign_names(files: &[ReportInput]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    for t in files.iter().filter_map(|(_, t)| t.as_ref().ok()) {
        for row in t.rows() {
            let name = row.text(CAMPAIGN);
            if !name.is_empty() && seen.insert(normalize(&name)) {
                names.push(name);
            }
        }
    }
    names
}

/// A campaign with a name and nothing planned: no keyword, negative or group to compare with.
fn bare(name: String) -> Campaign {
    Campaign {
        slug: crate::input::slugify(&name),
        name,
        kind: Default::default(),
        app_store: None,
        intent: Intent::Generic,
        daily_budget: Cents(0),
        bid_strategy: BidStrategy::ManualCpc,
        rationale: String::new(),
        planned_ad_groups: Vec::new(),
        ad_groups: Vec::new(),
        asset_groups: Vec::new(),
        negatives: Vec::new(),
        assets: None,
    }
}
