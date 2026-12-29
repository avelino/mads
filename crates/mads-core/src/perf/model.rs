//! What `mads optimize` learned from the reports, as the agents read it.

use serde::{Deserialize, Serialize};

use super::{
    app_events::AppPerf,
    conversions::ConversionActionPerf,
    drift::Drift,
    networks::NetworkPerf,
    table::{ReportKind, Window},
};
use crate::google::{
    Account, AdGroup, BidStrategy, Campaign, Cents, Issue, Keyword, MatchType, fold_accents,
    normalize,
};

/// Below this many days or clicks a campaign's numbers are noise: agents fix structure only.
pub const THIN_DAYS: u32 = 14;
pub const THIN_CLICKS: u64 = 100;
/// This many conversions judge a campaign even before `THIN_DAYS`: they are what bidding learns from.
pub const JUDGE_CONVERSIONS: f64 = 30.0;
/// A campaign enabled this long without one impression is broken, not waiting for data.
pub const STALLED_DAYS: u32 = 7;
/// A text rated Low with fewer impressions than this is not judged yet, unless it spent money.
pub const ASSET_JUDGE_IMPRESSIONS: u64 = 100;
/// An ad with fewer clicks than this is not compared with the others of its group: a rate over
/// fewer than 100 clicks moves by whole points with one click.
pub const AD_JUDGE_CLICKS: u64 = 100;
/// Two ads are compared on conversion rate only when they have this many conversions together.
/// Below 10 conversions, one sale more or less flips which ad looks better.
pub const AD_JUDGE_CONVERSIONS: f64 = 10.0;
/// An ad trails when its rate is at least this percent below the best ad's rate of the group.
/// A smaller gap is inside what two copies of the same ad show by chance at these sample sizes.
pub const AD_GAP_PCT: u32 = 30;
/// Days a rewritten Search ad runs next to the old one before the two are compared. Four full
/// weeks cover the weekly cycle of the traffic four times.
pub const AD_TEST_DAYS: u32 = 28;
/// Search terms kept per ad group, by cost. The rest are summed, not listed.
pub const TERMS_PER_GROUP: usize = 30;

/// The account as it ran, and what the reports say about it. Stored in `workspace.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Live {
    /// The account of the run being optimized. Anything in it that the new account drops is
    /// paused at export.
    pub baseline: Account,
    pub performance: Performance,
}

impl Live {
    /// Normalized names of every campaign the live account is known to have: the base run's, the
    /// reports' and the ones outside the run (a takeover is not a new campaign).
    pub fn known_campaigns(&self) -> std::collections::BTreeSet<String> {
        let p = &self.performance;
        self.baseline
            .campaigns
            .iter()
            .map(|c| &c.name)
            .chain(p.campaigns.iter().map(|c| &c.name))
            .chain(&p.ignored_campaigns)
            .chain(p.outside.iter().map(|o| &o.name))
            .map(|n| normalize(n))
            .collect()
    }

    /// E45: with `--no-new-campaigns`, a campaign the live account does not have is refused. One
    /// issue per new campaign. Empty without the mode.
    pub fn new_campaign_issues(&self, campaigns: &[Campaign]) -> Vec<Issue> {
        if !self.performance.no_new_campaigns {
            return Vec::new();
        }
        let known = self.known_campaigns();
        let new = campaigns
            .iter()
            .enumerate()
            .filter(|(_, c)| !known.contains(&normalize(&c.name)));
        new.map(|(i, c)| {
            let msg = format!(
                "'{}' is not a campaign of the live account and this run has --no-new-campaigns: change only the campaigns that already run; leftover budget stays unused",
                c.name
            );
            Issue::error("E45", format!("campaigns[{i}].name"), msg)
        })
        .collect()
    }

    /// E51: in an `--alongside` run, a plan campaign named like a campaign of the live account
    /// that is not the run's own. The Editor import matches campaigns by name, so it would change
    /// the live one. Empty without the mode.
    pub fn alongside_issues(&self, campaigns: &[Campaign]) -> Vec<Issue> {
        if !self.performance.alongside {
            return Vec::new();
        }
        let own: std::collections::BTreeSet<String> = self
            .baseline
            .campaigns
            .iter()
            .map(|c| normalize(&c.name))
            .collect();
        let known = self.known_campaigns();
        campaigns
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                let name = normalize(&c.name);
                known.contains(&name) && !own.contains(&name)
            })
            .map(|(i, c)| {
                let msg = format!(
                    "'{}' is the name of a campaign the live account has, and this run only adds campaigns next to it (--alongside): pick another name",
                    c.name
                );
                Issue::error("E51", format!("campaigns[{i}].name"), msg)
            })
            .collect()
    }

    /// E52: in an `--alongside` run, a new keyword with the text and match type of a keyword
    /// that serves in a live campaign outside the run. A keyword the base run already had is not
    /// new. Empty without the mode.
    pub fn live_keyword_issues(&self, campaigns: &[Campaign]) -> Vec<Issue> {
        let mut out = Vec::new();
        for (i, c) in campaigns.iter().enumerate() {
            for (j, g) in c.ad_groups.iter().enumerate() {
                let path = format!("campaigns[{i}].ad_groups[{j}]");
                out.extend(self.group_keyword_issues(&c.name, g, &path));
            }
        }
        out
    }

    /// E52 for the keywords of one ad group of `campaign`, at `<path>.keywords[k]`.
    pub fn group_keyword_issues(&self, campaign: &str, g: &AdGroup, path: &str) -> Vec<Issue> {
        if !self.performance.alongside {
            return Vec::new();
        }
        let had = self.baseline_keywords(campaign);
        g.keywords
            .iter()
            .enumerate()
            .filter(|(_, k)| !had.contains(&(fold_accents(&k.text), match_word(k.match_type))))
            .filter_map(|(k, kw)| {
                let live = self.live_keyword(campaign, kw)?;
                let msg = format!(
                    "{} keyword '{}' already serves in the live campaign '{}', and this run only adds campaigns next to it (--alongside): drop it or change its words; the other match type is allowed",
                    match_word(kw.match_type),
                    kw.text,
                    live.campaign
                );
                Some(Issue::error("E52", format!("{path}.keywords[{k}]"), msg))
            })
            .collect()
    }

    /// The live keyword that `k` would repeat, in a campaign that is not `campaign`. Accents do
    /// not count: Google serves "carménère" and "carmenere" as one search.
    pub fn live_keyword(&self, campaign: &str, k: &Keyword) -> Option<&super::LiveKeyword> {
        let (text, own) = (fold_accents(&k.text), normalize(campaign));
        self.performance.live_keywords.iter().find(|l| {
            l.match_type == k.match_type
                && fold_accents(&l.text) == text
                && normalize(&l.campaign) != own
        })
    }

    /// Text (accents folded, as E52 compares) and match type of every keyword the base run gave
    /// `campaign`.
    fn baseline_keywords(
        &self,
        campaign: &str,
    ) -> std::collections::BTreeSet<(String, &'static str)> {
        let key = normalize(campaign);
        self.baseline
            .campaigns
            .iter()
            .filter(|c| normalize(&c.name) == key)
            .flat_map(|c| &c.ad_groups)
            .flat_map(|g| &g.keywords)
            .map(|k| (fold_accents(&k.text), match_word(k.match_type)))
            .collect()
    }

    /// E47: with `--only-campaign` or `--only-group`, the plan touches nothing outside the scope. A
    /// campaign of the plan must be in it, and a campaign that is in only for some groups keeps its
    /// budget, kind and bid strategy and lists no other group. Empty without a scope.
    pub fn scope_issues(&self, campaigns: &[Campaign]) -> Vec<Issue> {
        let scope = &self.performance.scope;
        let mut issues = Vec::new();
        if scope.is_empty() {
            return issues;
        }
        let known = self.known_campaigns();
        for (i, c) in campaigns.iter().enumerate() {
            let path = format!("campaigns[{i}]");
            if !scope.in_scope(&c.name) {
                // A name the account does not have is E45, so a campaign gets one issue.
                if known.contains(&normalize(&c.name)) {
                    let msg = format!(
                        "'{}' is outside this run's scope (--only-campaign, --only-group): leave it out of the plan, the import does not touch it",
                        c.name
                    );
                    issues.push(Issue::error("E47", format!("{path}.name"), msg));
                }
                continue;
            }
            if scope.group_only(&c.name) {
                issues.extend(self.group_only_issues(c, &path));
            }
        }
        issues
    }

    fn group_only_issues(&self, c: &Campaign, path: &str) -> Vec<Issue> {
        let scope = &self.performance.scope;
        let mut issues = Vec::new();
        let kept = |what: &str, value: String| {
            format!(
                "'{}' is in this run only for its groups (--only-group): keep {what} {value}, the campaign itself is outside the scope and the import leaves it as it is",
                c.name
            )
        };
        if let Some(was) = self
            .baseline
            .campaigns
            .iter()
            .find(|b| normalize(&b.name) == normalize(&c.name))
        {
            if was.daily_budget != c.daily_budget {
                let msg = kept("daily_budget", was.daily_budget.format_budget(false));
                issues.push(Issue::error("E47", format!("{path}.daily_budget"), msg));
            }
            if was.kind != c.kind {
                let msg = kept("kind", was.kind.label().to_string());
                issues.push(Issue::error("E47", format!("{path}.kind"), msg));
            }
            if was.bid_strategy != c.bid_strategy {
                let mut ran = was.bid_strategy.label().to_string();
                if let BidStrategy::MaximizeClicks { max_cpc: Some(cpc) } = &was.bid_strategy {
                    ran = format!("{ran} with a max CPC of {}", cpc.format_budget(false));
                }
                let msg = kept("bid strategy", ran);
                issues.push(Issue::error("E47", format!("{path}.bid_strategy"), msg));
            }
        }
        // The plan writes its groups as `ad_groups`, whatever the kind. Each name counts once.
        let planned: Vec<&String> = c.planned_ad_groups.iter().map(|g| &g.name).collect();
        let built: Vec<&String> = c.ad_groups.iter().map(|g| &g.name).collect();
        let assets: Vec<&String> = c.asset_groups.iter().map(|g| &g.name).collect();
        let mut seen = std::collections::BTreeSet::new();
        for (list, names) in [
            ("ad_groups", planned),
            ("ad_groups", built),
            ("asset_groups", assets),
        ] {
            for (j, name) in names.into_iter().enumerate() {
                if scope.group_in(&c.name, name) || !seen.insert(normalize(name)) {
                    continue;
                }
                let msg = format!(
                    "'{name}' is not a group of this run's scope (--only-group): '{}' lists only {}",
                    c.name,
                    scope.groups_of(&c.name).collect::<Vec<_>>().join(", ")
                );
                issues.push(Issue::error("E47", format!("{path}.{list}[{j}]"), msg));
            }
        }
        issues
    }
}

/// The part of a live account a run may change: `mads optimize --only-campaign` names whole
/// campaigns and `--only-group` names groups, whose campaign stays as it is. Empty means the whole
/// account. Everything outside it is handled like a campaign outside the run: no row is written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    /// Campaigns in the scope as a whole.
    #[serde(default)]
    pub campaigns: Vec<String>,
    /// Groups in the scope. Their campaign is touched only through them, unless it is also listed
    /// in `campaigns`.
    #[serde(default)]
    pub groups: Vec<ScopedGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopedGroup {
    pub campaign: String,
    pub group: String,
}

impl Scope {
    pub fn is_empty(&self) -> bool {
        self.campaigns.is_empty() && self.groups.is_empty()
    }

    pub fn has_groups(&self) -> bool {
        !self.groups.is_empty()
    }

    /// The scope as one phrase: the campaigns, then `groups Campaign / Group, ...`.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.campaigns.is_empty() {
            parts.push(self.campaigns.join(", "));
        }
        if self.has_groups() {
            let groups: Vec<String> = self
                .groups
                .iter()
                .map(|g| format!("{} / {}", g.campaign, g.group))
                .collect();
            parts.push(format!("groups {}", groups.join(", ")));
        }
        parts.join(" and ")
    }

    /// The whole campaign is in the scope.
    pub fn has_campaign(&self, campaign: &str) -> bool {
        let key = normalize(campaign);
        self.campaigns.iter().any(|c| normalize(c) == key)
    }

    /// The campaign is touched only through its listed groups.
    pub fn group_only(&self, campaign: &str) -> bool {
        !self.has_campaign(campaign) && self.groups_of(campaign).next().is_some()
    }

    /// The campaign is in the run: an empty scope, a whole campaign or a group-only one.
    pub fn in_scope(&self, campaign: &str) -> bool {
        self.is_empty() || self.has_campaign(campaign) || self.groups_of(campaign).next().is_some()
    }

    /// The group is in the run: everything with an empty scope, every group of a whole campaign,
    /// the listed groups of a group-only campaign and nothing else.
    pub fn group_in(&self, campaign: &str, group: &str) -> bool {
        if self.is_empty() || self.has_campaign(campaign) {
            return true;
        }
        let key = normalize(group);
        self.groups_of(campaign).any(|g| normalize(g) == key)
    }

    /// The listed groups of a campaign, as written in the scope.
    pub fn groups_of<'a>(&'a self, campaign: &str) -> impl Iterator<Item = &'a str> {
        let key = normalize(campaign);
        self.groups
            .iter()
            .filter(move |g| normalize(&g.campaign) == key)
            .map(|g| g.group.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Performance {
    pub window: Option<Window>,
    pub reports: Vec<ReportFile>,
    /// Files that are not a report mads understands, with the reason.
    pub unknown_files: Vec<String>,
    /// Campaigns in the reports that are not in the run, such as older campaigns of the account.
    pub ignored_campaigns: Vec<String>,
    /// The numbers of the campaigns in `ignored_campaigns`, when a campaigns report has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<OutsideCampaign>,
    /// The Ads report rows of campaigns outside the run, by ad group and nothing else. Only
    /// `lock_final_urls` reads it (E43 on a takeover): it never reaches the agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_ads: Vec<CampaignPerf>,
    /// Campaigns outside the run that `--pause-outside-run` pauses in the import. Empty without
    /// the flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pause_outside_run: Vec<String>,
    /// Campaigns outside the run that keep running with the daily budget `--outside-budget`
    /// gives them. Guardrails count this amount in place of the live one. Empty without the flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_budget: Vec<OutsideBudget>,
    /// `mads optimize --no-new-campaigns`: the plan may change only campaigns the account has.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_new_campaigns: bool,
    /// `mads optimize --only-campaign` and `--only-group`: the part of the account the run may
    /// change. Empty means all of it.
    #[serde(default, skip_serializing_if = "Scope::is_empty")]
    pub scope: Scope,
    /// `mads generate --alongside`: the run only adds campaigns next to a live account, so a plan
    /// campaign may not take the name of one the account has (E51). Later optimize runs inherit it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alongside: bool,
    /// The first `--alongside` run: its campaigns and ad groups come from `gaps.toml`, so the plan
    /// mission writes the brand kit only and `set_account_plan` is refused. Not inherited.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_fixed: bool,
    /// The first `--alongside` run: by catalog id, the searches `mads gaps` found for an approved
    /// product. Every upsert of its ad group keeps each one as a phrase keyword. Not inherited.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub seeds: std::collections::BTreeMap<String, Vec<String>>,
    /// The first `--alongside` run: by catalog id, the seeds with the most clicks in the search
    /// terms report (`alongside::EXACT_TWINS` at most). Every upsert of the product's ad group
    /// keeps each one as an exact keyword. Not inherited.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub exact_seeds: std::collections::BTreeMap<String, Vec<String>>,
    /// `--alongside`: the words of the approved products' `gaps.toml` keywords (folded,
    /// connectors left out), set by the first run and inherited by every optimize. They keep
    /// picking the live keywords E52 checks (`alongside::product_words`) after the seeds, which
    /// are not inherited, are gone. Empty in files written before it existed.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub seed_words: std::collections::BTreeSet<String>,
    /// `--alongside`: the keywords that serve in live campaigns outside the run and name a product
    /// of the run. A new keyword with the same text and match type is E52. Every optimize of the
    /// run reads them again from its own reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_keywords: Vec<super::LiveKeyword>,
    /// `--alongside`: the names of the run's own campaigns, set by the first run and inherited by
    /// every optimize. A scoped optimize saves only its scope in its account, so the account alone
    /// would let a later run see the others as live. Empty in files written before it existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_campaigns: Vec<String>,
    /// `--alongside`: the searches of the run's products in every campaign of the account before
    /// the run existed. Inherited by every optimize of the run. Report only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demand_before: Option<super::Demand>,
    /// `mads optimize` of an `--alongside` run: the same searches in its reports. Report only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demand_now: Option<super::Demand>,
    /// The first `--alongside` run: the `live_negative` of `gaps.toml` for the approved products.
    /// Never exported: a report section. Not inherited.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_negatives: Vec<crate::gaps::LiveNegative>,
    /// What changed in Google Ads since the base run exported its account.
    #[serde(default, skip_serializing_if = "Drift::is_empty")]
    pub drift: Drift,
    pub campaigns: Vec<CampaignPerf>,
    /// The reports cover different dates: totals of one and rows of another do not add up.
    #[serde(default)]
    pub mixed_windows: bool,
    /// Daily budget the enabled campaigns leave unspent: budget minus average daily cost, summed.
    #[serde(default)]
    pub idle_budget: Option<f64>,
    /// Kinds of report the folder lacks. Without keywords and search terms, keywords are blind.
    #[serde(default)]
    pub missing_reports: Vec<ReportKind>,
    /// File the advertiser's app events came from (`--app-events`). None without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_events_file: Option<String>,
    /// App campaigns whose store has no row in the app events file for the report window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_events_missing: Vec<String>,
    /// The `--business` file the input of the run came from. None keeps the base run's input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub business_file: Option<String>,
    /// Top level keys of that file that differ from the base run's input, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub business_changes: Vec<String>,
}

/// A match type as a word of a message.
fn match_word(m: MatchType) -> &'static str {
    match m {
        MatchType::Phrase => "phrase",
        MatchType::Exact => "exact",
    }
}

/// A campaign of the reports that the run does not manage. The plan does not touch it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OutsideCampaign {
    pub name: String,
    pub live_status: Option<LiveStatus>,
    pub budget: Option<f64>,
    pub metrics: Metrics,
    /// Its cost as a percent of the cost of every campaign in the reports.
    pub cost_share_pct: Option<f64>,
    /// Enabled and spending without converting, while the account converts. See
    /// `OUTSIDE_COST_SHARE_PCT` and `THIN_CLICKS`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spends_blind: bool,
}

/// The daily budget a campaign outside the run gets from `--outside-budget`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutsideBudget {
    /// The campaign as the reports spell it.
    pub name: String,
    pub daily: Cents,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportFile {
    pub file: String,
    pub kind: ReportKind,
    pub rows: usize,
    #[serde(default)]
    pub window: Option<Window>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub impressions: u64,
    pub clicks: u64,
    /// Account currency units.
    pub cost: f64,
    pub conversions: f64,
    pub conversion_value: f64,
    pub ctr_pct: Option<f64>,
    pub avg_cpc: Option<f64>,
    pub cost_per_conversion: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    Enabled,
    Paused,
    Removed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CampaignPerf {
    pub name: String,
    pub live_status: Option<LiveStatus>,
    /// Google's status reasons, such as "limited by policy" or "no ads".
    pub status_reasons: String,
    pub budget: Option<f64>,
    /// The bid strategy type as the campaign report writes it. Empty without that column.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bid_strategy: String,
    pub metrics: Metrics,
    pub lost_to_budget_pct: Option<f64>,
    pub lost_to_rank_pct: Option<f64>,
    /// Days from the first day with impressions to the end of the window. Only day rows know it.
    #[serde(default)]
    pub days_running: Option<u32>,
    /// Cost per day over `days_running`, or over the window without day rows.
    #[serde(default)]
    pub avg_daily_cost: Option<f64>,
    /// `avg_daily_cost` as a share of the daily budget. Over 100 means the budget limits it.
    #[serde(default)]
    pub budget_use_pct: Option<f64>,
    /// Too little data to judge performance: fix structure only.
    pub thin: bool,
    /// Enabled with no ads, or no impressions for `STALLED_DAYS`: broken, not short of data.
    #[serde(default)]
    pub stalled: bool,
    /// Clicks enough to judge and no conversion while another campaign converts: its result is
    /// not measured, or there is none. Its budget buys nothing anyone can see.
    #[serde(default)]
    pub untracked: bool,
    /// Why it is untracked when the conversion action report says so, such as
    /// `NO_ACTION_FOR_STORE`. None for the plain case of clicks with no conversion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untracked_reason: Option<String>,
    /// Conversion actions it counted, the ones with most conversions first. Only the conversion
    /// action report knows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversion_actions: Vec<ConversionActionPerf>,
    /// Actions that converted for a Search or Demand Gen campaign and are not installs, in an
    /// account whose goal is installs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_goal_actions: Vec<String>,
    /// Share of cost and conversions and the CTR per network. Only the network report knows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<NetworkPerf>,
    /// An App campaign whose Display CTR is above `DISPLAY_CTR_PCT`: its installs may be
    /// accidental clicks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accidental_display_clicks: bool,
    /// Cost Google does not show by search term: the campaign cost minus the listed terms.
    pub hidden_terms_cost: Option<f64>,
    pub ad_groups: Vec<AdGroupPerf>,
    /// What the app's own analytics counted for the store of an App campaign (`--app-events`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppPerf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AdGroupPerf {
    pub name: String,
    /// Status in Google Ads. Only the ad group and asset group reports know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_status: Option<LiveStatus>,
    /// Totals from the ad group report. Without it, the sum of the keywords stands in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Metrics>,
    pub keywords: Vec<KeywordPerf>,
    /// Most expensive first. `digest` keeps at most `TERMS_PER_GROUP`, `account_detail` all.
    pub search_terms: Vec<TermPerf>,
    pub search_terms_total: usize,
    /// Cost of every term of the group with zero conversions.
    pub cost_without_conversions: f64,
    pub assets: Vec<AssetPerf>,
    /// One per ad, from the ads report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ads: Vec<AdPerf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// The CPC is under what the auction asks to show on the first page.
    BelowFirstPage,
    RarelyShown,
    LowQuality,
}

/// A keyword match type as Google Ads reports it. `MatchType` holds only what a plan can write:
/// Broad is in the account when auto-applied recommendations or a hand edit add it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportedMatch {
    Broad,
    Phrase,
    Exact,
}

impl ReportedMatch {
    /// The Criterion Type Editor writes for a keyword of this match type.
    pub fn label(self) -> &'static str {
        match self {
            ReportedMatch::Broad => "Broad",
            ReportedMatch::Phrase => "Phrase",
            ReportedMatch::Exact => "Exact",
        }
    }
}

impl From<MatchType> for ReportedMatch {
    fn from(m: MatchType) -> Self {
        match m {
            MatchType::Phrase => ReportedMatch::Phrase,
            MatchType::Exact => ReportedMatch::Exact,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeywordPerf {
    pub text: String,
    /// None when the report names a match type mads does not know.
    pub match_type: Option<ReportedMatch>,
    /// Status of the keyword in Google Ads. Only a keyword report with a status column knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_status: Option<LiveStatus>,
    /// The report's plain `Status` says it cannot serve: its campaign or ad group is paused,
    /// removed or ended. The keywords report rarely has a campaign or ad group status column.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_serving: bool,
    pub status_reasons: String,
    pub signals: Vec<Signal>,
    pub max_cpc: Option<f64>,
    pub quality_score: Option<f64>,
    pub first_page_bid: Option<f64>,
    pub top_of_page_bid: Option<f64>,
    pub metrics: Metrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermState {
    /// Already a keyword of the ad group.
    Keyword,
    /// Blocked by a negative of the run.
    Negative,
    /// Excluded in Google Ads by hand.
    Excluded,
    New,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TermPerf {
    pub text: String,
    pub match_type: String,
    pub state: TermState,
    pub metrics: Metrics,
}

/// Google's rating of an asset, whatever the interface language called it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum AssetLabel {
    Best,
    Good,
    Low,
    Learning,
    Pending,
    /// No rating, or one mads does not know.
    #[default]
    Unknown,
}

/// Older workspaces stored the report text (`Low`, `Not applicable`), newer ones snake_case.
impl From<String> for AssetLabel {
    fn from(text: String) -> Self {
        AssetLabel::parse(&text)
    }
}

impl AssetLabel {
    /// Also reads the snake_case names and `Not applicable` (as `Unknown`).
    /// `Melhor`, `Bom`, `Baixo`, `Aprendendo`, `Pendente` and their English names.
    pub fn parse(text: &str) -> AssetLabel {
        match crate::input::fold(text).as_str() {
            "melhor" | "best" => AssetLabel::Best,
            "bom" | "good" => AssetLabel::Good,
            "baixo" | "low" => AssetLabel::Low,
            "aprendendo" | "learning" => AssetLabel::Learning,
            "pendente" | "pending" => AssetLabel::Pending,
            _ => AssetLabel::Unknown,
        }
    }
}

/// An asset of an ad group (RSA text), of an asset group (image campaigns) or of an app ad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetPerf {
    pub text: String,
    pub kind: String,
    pub label: AssetLabel,
    /// The rating as the report wrote it. Empty when the report has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label_text: String,
    pub impressions: u64,
    #[serde(default)]
    pub clicks: u64,
    #[serde(default = "no_cost")]
    pub cost: Cents,
    #[serde(default)]
    pub conversions: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctr_pct: Option<f64>,
    /// The position (1 to 3 for headlines, 1 or 2 for descriptions) the asset is pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<LiveStatus>,
}

fn no_cost() -> Cents {
    Cents(0)
}

/// Google's own grade of an RSA, in either language.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum AdStrength {
    Excellent,
    Good,
    Average,
    Poor,
    Pending,
    #[default]
    Unknown,
}

/// Reads the report wording as well as the snake_case names, like `AssetLabel`.
impl From<String> for AdStrength {
    fn from(text: String) -> Self {
        AdStrength::parse(&text)
    }
}

impl AdStrength {
    /// `Excelente`, `Boa`, `Média`, `Ruim`, `Pendente` and their English names.
    pub fn parse(text: &str) -> AdStrength {
        match crate::input::fold(text).as_str() {
            "excelente" | "excellent" => AdStrength::Excellent,
            "boa" | "bom" | "good" => AdStrength::Good,
            "media" | "average" => AdStrength::Average,
            "ruim" | "fraca" | "poor" => AdStrength::Poor,
            "pendente" | "pending" => AdStrength::Pending,
            _ => AdStrength::Unknown,
        }
    }
}

/// A headline or description of an ad as the ads report lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdText {
    pub text: String,
    /// The position the text is pinned to. None when it floats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<u8>,
}

/// One row of the ads report.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AdPerf {
    /// Google's ad id. Empty when the report has no such column.
    pub id: String,
    pub status: Option<LiveStatus>,
    pub ad_type: String,
    pub ad_strength: AdStrength,
    pub final_url: String,
    pub headlines: Vec<AdText>,
    pub descriptions: Vec<AdText>,
    pub metrics: Metrics,
}

impl Metrics {
    pub fn add(&mut self, o: &Metrics) {
        self.impressions += o.impressions;
        self.clicks += o.clicks;
        self.cost += o.cost;
        self.conversions += o.conversions;
        self.conversion_value += o.conversion_value;
        self.derive();
    }

    /// Fills the ratios from the totals. None when the divisor is zero.
    pub fn derive(&mut self) {
        let ratio = |a: f64, b: f64| (b > 0.0).then(|| (a / b * 100.0).round() / 100.0);
        self.ctr_pct = ratio(self.clicks as f64 * 100.0, self.impressions as f64);
        self.avg_cpc = ratio(self.cost, self.clicks as f64);
        self.cost_per_conversion = ratio(self.cost, self.conversions);
    }
}

/// The kind of bidding a strategy name stands for, in Portuguese or English. A name mads does
/// not know is its own kind, so it never passes for one of the three mads writes.
fn bid_family(name: &str) -> String {
    let n = crate::input::fold(name);
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["valor", "value", "roas"]) {
        "value".into()
    } else if has(&["manual"]) {
        "manual".into()
    } else if has(&["convers"]) {
        "conversions".into()
    } else if has(&["clique", "click"]) {
        "clicks".into()
    } else {
        n
    }
}

impl CampaignPerf {
    /// The campaign bids in Google Ads with another strategy than `label`, the one a run
    /// exports: somebody changed it outside mads, by hand or by auto-applied recommendations.
    /// False when the reports do not say how it bids.
    pub fn bids_unlike(&self, label: &str) -> bool {
        !self.bid_strategy.is_empty() && bid_family(&self.bid_strategy) != bid_family(label)
    }
}

/// What the reports say about the ads of one group, when they have enough data to say it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "finding", rename_all = "snake_case")]
pub enum AdFinding {
    /// Texts (RSA headlines and descriptions, asset group or app ad assets) Google rates Low
    /// after they ran: the ones to replace.
    LowAssets { texts: Vec<String> },
    /// An enabled ad that trails the best ad of its group on a measured rate, with enough clicks
    /// (and conversions, for CVR) to say so. Ad strength is not read: it is Google's grade of
    /// the ad, not a result. `ad` is Google's ad id, or the first headline without one.
    TrailingAd {
        ad: String,
        metric: AdMetric,
        rate_pct: f64,
        best_pct: f64,
    },
    /// The group converts and Google rates assets, but none is Best: no text is proven to keep,
    /// so replace the Low ones only.
    NoBestAsset,
}

/// The rate a `TrailingAd` was judged on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdMetric {
    /// Conversions over clicks.
    Cvr,
    /// Clicks over impressions.
    Ctr,
}

impl AdMetric {
    fn name(self) -> &'static str {
        match self {
            AdMetric::Cvr => "conversion rate",
            AdMetric::Ctr => "click-through rate",
        }
    }
}

/// How a finding names an ad: its id, or the first headline when the report has no id column.
/// None when the report gives neither: such an ad is compared but never named.
pub(crate) fn ad_name(ad: &AdPerf) -> Option<String> {
    if !ad.id.is_empty() {
        return Some(ad.id.clone());
    }
    ad.headlines
        .first()
        .map(|h| h.text.clone())
        .filter(|t| !t.trim().is_empty())
}

/// What makes two report rows one ad: the id, or the creative when the report has no id.
fn ad_key(ad: &AdPerf) -> String {
    if !ad.id.is_empty() {
        return format!("id:{}", ad.id);
    }
    let texts = |v: &[AdText]| {
        v.iter()
            .map(|t| normalize(&t.text))
            .collect::<Vec<_>>()
            .join("\u{1f}")
    };
    format!(
        "creative:{}\u{1e}{}\u{1e}{}",
        texts(&ad.headlines),
        texts(&ad.descriptions),
        ad.final_url.trim().to_lowercase()
    )
}

/// The ad trails when its rate is at least `AD_GAP_PCT` percent under the top one. The small
/// slack keeps an exact gap, such as 7 against 10, from being missed by floating point.
fn trails(rate: f64, top: f64) -> bool {
    top > 0.0 && rate <= top * f64::from(100 - AD_GAP_PCT) / 100.0 + 1e-9
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

impl AdFinding {
    /// One line for the terminal and `report.md`.
    pub fn line(&self, at: &str) -> String {
        match self {
            AdFinding::LowAssets { texts } => {
                format!("{at}: replace the assets rated Low: {}", texts.join(", "))
            }
            AdFinding::TrailingAd {
                ad,
                metric,
                rate_pct,
                best_pct,
            } => format!(
                "{at}: ad {ad} trails the best ad on {}, {rate_pct}% against {best_pct}%",
                metric.name()
            ),
            AdFinding::NoBestAsset => {
                format!("{at}: converts but no asset is rated Best, keep what converts")
            }
        }
    }
}

impl AdGroupPerf {
    /// Ad-level findings of the group. `thin` is the campaign flag: thin data moves nothing.
    pub fn ad_findings(&self, thin: bool) -> Vec<AdFinding> {
        if thin {
            return Vec::new();
        }
        let live =
            |s: Option<LiveStatus>| !matches!(s, Some(LiveStatus::Paused | LiveStatus::Removed));
        let low: Vec<String> = self
            .assets
            .iter()
            .filter(|a| a.label == AssetLabel::Low && live(a.status))
            .filter(|a| a.impressions >= ASSET_JUDGE_IMPRESSIONS || a.cost.0 > 0)
            .map(|a| a.text.clone())
            .collect();
        let rated = self.assets.iter().any(|a| {
            matches!(
                a.label,
                AssetLabel::Best | AssetLabel::Good | AssetLabel::Low
            )
        });
        let no_best = rated
            && self.totals().conversions > 0.0
            && !self.assets.iter().any(|a| a.label == AssetLabel::Best);
        let mut out = Vec::new();
        if !low.is_empty() {
            out.push(AdFinding::LowAssets { texts: low });
        }
        out.extend(self.trailing_ads());
        if no_best {
            out.push(AdFinding::NoBestAsset);
        }
        out
    }

    /// The ads that serve, one per ad: rows of one ad id (or of one creative when the report
    /// has no id) are summed, so an ad is never compared with itself. The first row stands for
    /// the ad. An ad serves when any of its rows is not paused or removed.
    pub(crate) fn serving_ads(&self) -> Vec<(&AdPerf, Metrics)> {
        let mut out: Vec<(String, &AdPerf, Metrics)> = Vec::new();
        for ad in self
            .ads
            .iter()
            .filter(|a| !matches!(a.status, Some(LiveStatus::Paused | LiveStatus::Removed)))
        {
            let key = ad_key(ad);
            match out.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, m)) => m.add(&ad.metrics),
                None => out.push((key, ad, ad.metrics.clone())),
            }
        }
        out.into_iter().map(|(_, ad, m)| (ad, m)).collect()
    }

    /// The enabled ads that trail the best one of the group. Conversion rate is compared when
    /// the conversions of the pair reach `AD_JUDGE_CONVERSIONS`, and then only on it: an ad that
    /// leads on conversion rate is not named for a lower click-through rate. Otherwise the
    /// click-through rate decides. An ad is named once.
    fn trailing_ads(&self) -> Vec<AdFinding> {
        let serving = self.serving_ads();
        let judged: Vec<(&AdPerf, &Metrics)> = serving
            .iter()
            .filter(|(_, m)| m.impressions > 0 && m.clicks >= AD_JUDGE_CLICKS)
            .map(|(a, m)| (*a, m))
            .collect();
        if judged.len() < 2 {
            return Vec::new();
        }
        let cvr = |m: &Metrics| m.conversions / m.clicks as f64 * 100.0;
        let ctr = |m: &Metrics| m.clicks as f64 / m.impressions as f64 * 100.0;
        let enough =
            |a: &Metrics, b: &Metrics| a.conversions + b.conversions >= AD_JUDGE_CONVERSIONS;
        // The CVR best is picked among the ads that have a partner to be compared with.
        let best_cvr = (0..judged.len())
            .filter(|&i| (0..judged.len()).any(|j| j != i && enough(judged[i].1, judged[j].1)))
            .max_by(|&i, &j| cvr(judged[i].1).total_cmp(&cvr(judged[j].1)));
        let best_ctr = judged
            .iter()
            .map(|(_, m)| *m)
            .max_by(|a, b| ctr(a).total_cmp(&ctr(b)));
        let mut out = Vec::new();
        for (i, (ad, m)) in judged.iter().enumerate() {
            let Some(name) = ad_name(ad) else { continue };
            let finding = |metric, rate: f64, top: f64| AdFinding::TrailingAd {
                ad: name.clone(),
                metric,
                rate_pct: round2(rate),
                best_pct: round2(top),
            };
            let eligible = best_cvr.filter(|&b| b == i || enough(m, judged[b].1));
            match eligible.map(|b| judged[b].1) {
                Some(b) if trails(cvr(m), cvr(b)) => {
                    out.push(finding(AdMetric::Cvr, cvr(m), cvr(b)))
                }
                Some(_) => {}
                None => {
                    if let Some(b) = best_ctr.filter(|b| trails(ctr(m), ctr(b))) {
                        out.push(finding(AdMetric::Ctr, ctr(m), ctr(b)));
                    }
                }
            }
        }
        out
    }

    /// Conversions of the group: the ad group report, else the ads report (an App group has no
    /// keywords to sum), else the keywords.
    pub(crate) fn conversions(&self) -> f64 {
        match (&self.metrics, self.ads.is_empty()) {
            (Some(m), _) => m.conversions,
            (None, false) => self.ads.iter().map(|a| a.metrics.conversions).sum(),
            (None, true) => self.totals().conversions,
        }
    }

    /// The ad group report's totals, or the sum of the keywords without it.
    pub fn totals(&self) -> Metrics {
        if let Some(m) = &self.metrics {
            return m.clone();
        }
        let mut sum = Metrics::default();
        for k in &self.keywords {
            sum.add(&k.metrics);
        }
        sum
    }
}

impl Performance {
    /// The missing reports that keyword decisions need.
    pub fn blind_reports(&self) -> Vec<String> {
        self.missing_reports
            .iter()
            .filter(|k| matches!(k, ReportKind::Keywords | ReportKind::SearchTerms))
            .map(|k| format!("{k:?}"))
            .collect()
    }

    /// What the reports say needs attention, one line each, for the terminal and `report.md`.
    pub fn findings(&self) -> Vec<String> {
        let names = |f: fn(&CampaignPerf) -> bool| -> Vec<&str> {
            self.campaigns
                .iter()
                .filter(|c| f(c))
                .map(|c| c.name.as_str())
                .collect()
        };
        let mut out = Vec::new();
        let stalled = names(|c| c.stalled);
        if !stalled.is_empty() {
            out.push(format!(
                "stalled, no ads or no impression for {STALLED_DAYS} days, no more budget: {}",
                stalled.join(", ")
            ));
        }
        let untracked = names(|c| c.untracked && c.untracked_reason.is_none());
        if !untracked.is_empty() {
            out.push(format!(
                "clicks without conversions while others convert, no more budget: {}",
                untracked.join(", ")
            ));
        }
        let limited: Vec<String> = self
            .campaigns
            .iter()
            .filter(|c| c.metrics.conversions > 0.0)
            .filter_map(|c| Some((c, c.budget_use_pct?)))
            .filter(|(_, pct)| *pct >= 100.0)
            .map(|(c, pct)| format!("{} ({pct:.0}%)", c.name))
            .collect();
        if !limited.is_empty() {
            out.push(format!(
                "converting at the budget limit: {}",
                limited.join(", ")
            ));
        }
        if let Some(idle) = self.idle_budget.filter(|i| *i > 0.0) {
            out.push(format!("budget unspent every day: {idle:.2}"));
        }
        out.extend(self.ad_lines());
        out.extend(self.outside_lines());
        out.extend(self.app_event_lines());
        out.extend(self.conversion_lines());
        out.extend(self.network_lines());
        let blind = self.blind_reports();
        if !blind.is_empty() {
            out.push(format!(
                "missing reports, keywords kept as they ran: {}",
                blind.join(", ")
            ));
        }
        out
    }

    /// One line per ad finding of a group that has enough data.
    fn ad_lines(&self) -> Vec<String> {
        self.campaigns
            .iter()
            .flat_map(|c| {
                c.ad_groups.iter().flat_map(move |g| {
                    let at = format!("{} / {}", c.name, g.name);
                    g.ad_findings(c.thin).into_iter().map(move |f| f.line(&at))
                })
            })
            .collect()
    }

    /// One line per App campaign with app events, and one for the campaigns the file left out.
    fn app_event_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .campaigns
            .iter()
            .filter_map(|c| Some((c, c.app.as_ref()?)))
            .map(|(c, app)| {
                let mut line = format!(
                    "app events of {}: {} installs seen by the app, {} in-app actions",
                    c.name, app.app_installs_seen, app.in_app_actions
                );
                if let Some(pct) = app.install_to_action_pct {
                    line.push_str(&format!(" ({pct}% of the installs)"));
                }
                if let Some(cost) = app.cost_per_in_app_action {
                    line.push_str(&format!(", {cost:.2} per in-app action"));
                }
                if let Some(ratio) = app.store_vs_app_install_ratio {
                    line.push_str(&format!(
                        ", Google counts {ratio} conversions per install seen"
                    ));
                }
                line
            })
            .collect();
        if !self.app_events_missing.is_empty() {
            out.push(format!(
                "app events have no row for the report window, so these App campaigns are judged without them: {}",
                self.app_events_missing.join(", ")
            ));
        }
        out
    }

    /// Drops the report groups a group-only campaign has outside the scope, so nothing that walks
    /// the groups of the reports sees them.
    pub fn keep_scope(&mut self) {
        let scope = self.scope.clone();
        for c in self
            .campaigns
            .iter_mut()
            .filter(|c| scope.group_only(&c.name))
        {
            c.ad_groups.retain(|g| scope.group_in(&c.name, &g.name));
        }
    }

    pub fn campaign(&self, name: &str) -> Option<&CampaignPerf> {
        let key = crate::google::normalize(name);
        self.campaigns
            .iter()
            .find(|c| crate::google::normalize(&c.name) == key)
    }

    /// The ads of a campaign outside the run, matched like `campaign`.
    pub fn outside_ads_of(&self, name: &str) -> Option<&CampaignPerf> {
        let key = crate::google::normalize(name);
        self.outside_ads
            .iter()
            .find(|c| crate::google::normalize(&c.name) == key)
    }
}
