//! The whole account as one Google Ads Editor import file.
//!
//! The format is the one Editor exports (checked against an export of version 2.13.3): UTF-16 LE
//! with a BOM, tab separated, LF line endings, no row type column (the filled columns say what a
//! row is), money with a dot and 2 decimals. Search and App rows match that export for campaigns,
//! ad groups, ads and positive keywords. Campaign negatives are written once per Search campaign
//! as `Campaign Negative Phrase` or `Campaign Negative Exact` with an empty Ad Group, so Editor
//! imports them on the Negatives tab rather than as positive Phrase keywords. Ad-group negatives
//! use `Negative Phrase` or `Negative Exact` with the Ad Group filled. Performance Max rows follow
//! Google's documented headers, not imported yet. Pictures are not in the file: Editor neither
//! exports nor imports the link between an ad and its images.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Account, AdGroup, AssetGroup, BidStrategy, BrandKit, Campaign, CampaignKind, CsvFile,
    MAX_DESCRIPTIONS, MAX_ENABLED_RSA, MAX_HEADLINES, MatchType, MergedRsa, Rsa, SEARCH_NETWORKS,
    merge_rsa, normalize,
};
use crate::{
    input::{App, AppGoal, Guardrails, Input, fold, page_key},
    money::Cents,
    perf::{
        AD_JUDGE_CONVERSIONS, AdFinding, AdGroupPerf, AdPerf, AdText, Live, LiveStatus, ReportKind,
        ReportedMatch, ad_name,
    },
};

/// Path of the file under the platform directory.
pub const EDITOR_FILE: &str = "editor/account.csv";
/// The Paused rows of a replaced App or Demand Gen ad, imported after the new ad posts.
pub const PAUSE_FILE: &str = "editor/pause-old-ads.csv";

const ACTIVE: &str = "Enabled";
const PAUSED: &str = "Paused";
/// The bid Editor fills in when a field does not apply to the bid strategy. Every ad group of a
/// real export carries it, and Editor warns "the ad group has no bids" without it.
const MIN_BID: &str = "0.01";

/// Columns in the order Editor exports them. `Business name` and `Long headline N` come last:
/// Google documents them, but no real export has shown them yet.
pub fn editor_columns() -> Vec<String> {
    let mut c: Vec<String> = [
        "Campaign",
        "Campaign Type",
        "Networks",
        "Budget",
        "Budget type",
        "EU political ads",
        "Languages",
        "Bid Strategy Type",
        "App campaign store",
        "App campaign package name",
        "Campaign optimization",
        "Final URL suffix",
        "Ad Group",
        "Max CPC",
        "Max CPM",
        "Target CPV",
        "Target CPM",
        "Ad Group Type",
        "Location",
        "Keyword",
        "Criterion Type",
        "Final URL",
        "Ad type",
    ]
    .map(String::from)
    .into();
    c.extend((1..=5).map(|i| format!("Headline {i}")));
    c.extend((1..=5).map(|i| format!("Description {i}")));
    c.push("Asset Group".into());
    c.extend((6..=15).map(|i| format!("Headline {i}")));
    c.extend(["Path 1", "Path 2", "Campaign Status", "Ad Group Status"].map(String::from));
    c.extend(["Asset Group Status", "Status", "Business name"].map(String::from));
    c.extend((1..=5).map(|i| format!("Long headline {i}")));
    c
}

/// Columns an in-app action goal adds after the ones above. Only a file with such a campaign has
/// them, so the file of an installs account keeps its header. Google documents no column list for
/// this goal and no real export has shown them: the names are not verified against Editor.
const IN_APP_COLUMNS: [&str; 2] = ["Conversion action", "Target CPA"];

/// The CPC limit of a Search campaign on Maximize clicks. The name is not verified against a
/// real export, so the column is added only when a campaign has a cap.
const CPC_CAP_COLUMN: &str = "Max CPC Bid Limit";

/// Columns that hold the position of a pinned headline or description, one per text of the
/// merged ad. Only a file with a pinned ad has them, so a run without pins keeps its header.
/// Editor's export names them like this by our best knowledge: not checked against a real file.
pub(crate) fn position_columns() -> Vec<String> {
    let headlines = (1..=MAX_HEADLINES).map(|i| format!("Headline {i} position"));
    let descriptions = (1..=MAX_DESCRIPTIONS).map(|i| format!("Description {i} position"));
    headlines.chain(descriptions).collect()
}

/// One row as column name to value. Missing columns are empty.
#[derive(Default)]
pub(crate) struct Row(BTreeMap<String, String>);

impl Row {
    pub(crate) fn set(mut self, col: &str, value: impl Into<String>) -> Self {
        self.0.insert(col.to_string(), value.into());
        self
    }

    /// `Headline 2 position` for each pinned text of a merged ad. Unpinned texts get no cell.
    pub(crate) fn positions(mut self, name: &str, pins: &[Option<u8>]) -> Self {
        for (i, pin) in pins.iter().enumerate() {
            if let Some(n) = pin {
                self.0
                    .insert(format!("{name} {} position", i + 1), n.to_string());
            }
        }
        self
    }

    pub(crate) fn numbered(mut self, name: &str, from: usize, values: &[String]) -> Self {
        for (i, v) in values.iter().enumerate() {
            self.0.insert(format!("{name} {}", from + i), v.clone());
        }
        self
    }
}

/// `250.00`: Editor writes money with a dot and 2 decimals whatever the account language.
pub(crate) fn money(c: Cents) -> String {
    format!("{}.{:02}", c.0 / 100, c.0 % 100)
}

fn criterion(m: MatchType, negative: bool) -> &'static str {
    match (m, negative) {
        (MatchType::Phrase, false) => "Phrase",
        (MatchType::Exact, false) => "Exact",
        (MatchType::Phrase, true) => "Negative Phrase",
        (MatchType::Exact, true) => "Negative Exact",
    }
}

/// Editor label for a campaign-level negative. An empty Ad Group plus this value is what
/// Editor files as a campaign negative. `Negative Phrase` on an ad group row has been
/// imported as a positive Phrase keyword, so campaign negatives must not use that form.
fn campaign_negative_criterion(m: MatchType) -> &'static str {
    match m {
        MatchType::Phrase => "Campaign Negative Phrase",
        MatchType::Exact => "Campaign Negative Exact",
    }
}

struct Ctx<'a> {
    input: &'a Input,
    kit: Option<&'a BrandKit>,
    status: &'static str,
    live: Option<&'a Live>,
    /// Groups, as normalized (campaign, ad group), whose rewritten ad is left out of the file.
    held: Vec<(String, String)>,
}

/// The reports show the campaign in the account and not removed. A campaign of the baseline that
/// was never imported, or that the advertiser removed, gets no row: Editor would create it.
pub(crate) fn is_live(live: &Live, name: &str) -> bool {
    live.performance
        .campaign(name)
        .is_some_and(|p| match p.live_status {
            Some(s) => s != LiveStatus::Removed,
            None => !p.ad_groups.is_empty() || p.metrics.impressions > 0 || p.metrics.clicks > 0,
        })
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b)
}

/// The campaign of the live account's baseline named like `name`.
pub(crate) fn baseline_campaign<'a>(live: &'a Live, name: &str) -> Option<&'a Campaign> {
    live.baseline
        .campaigns
        .iter()
        .find(|c| same_name(&c.name, name))
}

/// Something the live account serves that the new account dropped. Names come from the live
/// account. `campaign` and `group` are the kept ones of the new account.
#[derive(Debug, Clone)]
pub(crate) enum Dropped<'a> {
    /// A whole campaign, any kind.
    Campaign { name: &'a str },
    /// An ad group of a kept campaign.
    AdGroup {
        campaign: &'a Campaign,
        name: &'a str,
    },
    /// A keyword of a kept ad group, with the match type the account has it in: a plan holds only
    /// Phrase and Exact, the account may also hold Broad.
    Keyword {
        campaign: &'a Campaign,
        group: &'a AdGroup,
        text: &'a str,
        match_type: ReportedMatch,
    },
    /// An asset group of a kept campaign.
    AssetGroup {
        campaign: &'a Campaign,
        name: &'a str,
    },
    /// The responsive search ad of a kept ad group that the new plan replaced. Importing the new
    /// ad adds it next to the old one, which keeps serving until it is paused. `group` is the
    /// baseline's, `kit` the baseline's brand kit: together they give the ad as it was exported.
    Ad {
        campaign: &'a Campaign,
        group: &'a AdGroup,
        kit: Option<&'a BrandKit>,
    },
    /// The responsive search ad of a kept ad group that the new plan replaced, with no Low text
    /// that ran: the new ad comes in enabled next to the old one and both serve for the test.
    /// No row pauses the old ad, so no exporter writes one for this item.
    AdTest {
        campaign: &'a Campaign,
        group: &'a AdGroup,
    },
    /// The responsive search ad of a kept ad group that the new plan replaced, with no finding
    /// on any ad of the group. The new ad is left out of the files and nothing is paused. `full`
    /// is true when the group would hold more than `MAX_ENABLED_RSA` enabled ads with the new
    /// one, and false when `guardrails.rewrite_only_on_findings` held a group that had room.
    AdHeld {
        campaign: &'a Campaign,
        group: &'a AdGroup,
        full: bool,
    },
    /// An ad the report shows serving in a kept Search ad group that is not the ad the baseline
    /// exported, and that the import pauses because it trails the best one. Its content comes
    /// from the report, and so does its final URL.
    LiveAd {
        campaign: &'a Campaign,
        group: &'a AdGroup,
        ad: &'a AdPerf,
    },
    /// The same for the ads of an App or Demand Gen ad group. `group` is the baseline's. `live`
    /// holds the enabled ads the Ads report lists for the group that the import pauses, with the
    /// page and texts they run on. Empty when the reports have no ad for the group: the paused
    /// row then names the ad of the baseline, unless `kept` has ads. `kept` holds the live Demand
    /// Gen ads the Editor file cannot write (video, carousel): they keep serving with no row.
    /// Empty for App. An empty `live` with a non-empty `kept` pauses nothing. The paused rows go
    /// to `PAUSE_FILE`, not to the Editor file.
    AssetAd {
        campaign: &'a Campaign,
        group: &'a AssetGroup,
        live: Vec<&'a AdPerf>,
        kept: Vec<&'a AdPerf>,
    },
    /// The ad of a kept App ad group that converts and whose only finding is texts rated Low: the
    /// rewrite is left out of the files and nothing is paused. `group` is the baseline's. The
    /// same when `edited`: the reports show the live ad no longer has the baseline's texts, so the
    /// operator changed it in Google Ads and the baseline cannot say what to replace or pause.
    AppAdHeld {
        campaign: &'a Campaign,
        group: &'a AssetGroup,
        edited: bool,
    },
}

/// The groups whose rewritten ad the files leave out (`Dropped::AdHeld` for Search,
/// `Dropped::AppAdHeld` for App), as normalized (campaign, group) names. A campaign has ad groups
/// or asset groups, never both, so the two kinds of key cannot meet.
pub(crate) fn held_ads(live: &Live, g: &Guardrails, new: &Account) -> Vec<(String, String)> {
    dropped_items(live, g, new)
        .into_iter()
        .filter_map(|d| match d {
            Dropped::AdHeld {
                campaign, group, ..
            } => Some((normalize(&campaign.name), normalize(&group.name))),
            Dropped::AppAdHeld {
                campaign, group, ..
            } => Some((normalize(&campaign.name), normalize(&group.name))),
            _ => None,
        })
        .collect()
}

/// Puts the ad the baseline exported back into every held group. `workspace.json` keeps the
/// rewrite that no file carried, and a later plan that leaves the group alone would export it as
/// a fourth enabled ad (Search) or swap the ad that converts (App). Pictures stay as planned.
/// A Search ad is put back with the brand kit it was exported with: the account kit may be a new
/// one, and merging it again would give the held group texts that no file carried. `search_held`
/// is false for a layout that exported the planned Search ad anyway (drive-folders): only the App
/// holds are put back then.
pub(crate) fn restore_held_ads(
    live: &Live,
    guard: &Guardrails,
    account: &mut Account,
    search_held: bool,
) {
    let held = held_ads(live, guard, account);
    let exported_kit = exported_kit(live.baseline.brand_kit.as_ref());
    for c in &mut account.campaigns {
        let Some(base) = baseline_campaign(live, &c.name) else {
            continue;
        };
        let campaign = normalize(&c.name);
        let is_held = |name: &str| held.contains(&(campaign.clone(), normalize(name)));
        for g in c
            .ad_groups
            .iter_mut()
            .filter(|g| search_held && is_held(&g.name))
        {
            if let Some(b) = base.ad_groups.iter().find(|b| same_name(&b.name, &g.name)) {
                g.rsa = b.rsa.clone();
                g.rsa.kit.get_or_insert_with(|| exported_kit.clone());
                g.final_url = b.final_url.clone();
            }
        }
        for g in c.asset_groups.iter_mut().filter(|g| is_held(&g.name)) {
            if let Some(b) = base
                .asset_groups
                .iter()
                .find(|b| same_name(&b.name, &g.name))
            {
                g.headlines = b.headlines.clone();
                g.descriptions = b.descriptions.clone();
            }
        }
    }
}

/// The kit an ad of the baseline was completed with: its headlines and descriptions, or none.
/// This is what `merged_or_plain` merges, so an ad that carries it merges as the baseline did.
fn exported_kit(kit: Option<&BrandKit>) -> BrandKit {
    BrandKit {
        headlines: kit.map(|k| k.headlines.clone()).unwrap_or_default(),
        descriptions: kit.map(|k| k.descriptions.clone()).unwrap_or_default(),
        differentiators: Vec::new(),
    }
}

/// The single owner of "what did the new plan drop": every live campaign, ad group, keyword and
/// asset group with no match by name in `new`. A dropped group hides its keywords: pausing the
/// group is enough.
pub(crate) fn dropped_items<'a>(
    live: &'a Live,
    guard: &Guardrails,
    new: &'a Account,
) -> Vec<Dropped<'a>> {
    let mut out = Vec::new();
    for old in live
        .baseline
        .campaigns
        .iter()
        .filter(|c| is_live(live, &c.name))
    {
        match new.campaigns.iter().find(|c| same_name(&c.name, &old.name)) {
            None if live.performance.scope.group_only(&old.name) => {
                out.extend(dropped_groups_of(live, old));
            }
            None => out.push(Dropped::Campaign { name: &old.name }),
            Some(c) => {
                dropped_in(live, old, (c, new.brand_kit.as_ref()), guard, &mut out);
                out.extend(stray_in(live, old, c));
            }
        }
    }
    out
}

/// A campaign the run keeps only for some groups (`--only-group`) is never paused as a whole: the
/// plan left it out, so only the groups of the scope are.
fn dropped_groups_of<'a>(live: &'a Live, old: &'a Campaign) -> Vec<Dropped<'a>> {
    let groups: Vec<Dropped<'a>> = match old.kind {
        CampaignKind::Search => old
            .ad_groups
            .iter()
            .map(|g| Dropped::AdGroup {
                campaign: old,
                name: g.name.as_str(),
            })
            .collect(),
        _ => old
            .asset_groups
            .iter()
            .map(|g| Dropped::AssetGroup {
                campaign: old,
                name: g.name.as_str(),
            })
            .collect(),
    };
    groups.into_iter().chain(stray_in(live, old, old)).collect()
}

/// Campaigns outside the run that `--pause-outside-run` pauses. The run named them, and they are
/// still enabled in the reports and not in the new account: nothing else gets a row, and a
/// removed campaign never does.
pub(crate) fn outside_to_pause<'a>(live: &'a Live, new: &Account) -> Vec<&'a str> {
    let p = &live.performance;
    let enabled_outside = |name: &str| {
        p.outside
            .iter()
            .any(|o| same_name(&o.name, name) && o.live_status == Some(LiveStatus::Enabled))
    };
    p.pause_outside_run
        .iter()
        .filter(|n| {
            let in_run = new.campaigns.iter().any(|c| same_name(&c.name, n.as_str()));
            !in_run && enabled_outside(n.as_str())
        })
        .map(String::as_str)
        .collect()
}

/// Campaigns outside the run that `--outside-budget` gives a new daily budget, with it. A
/// campaign the new account names is the plan's and takes its budget from there.
pub(crate) fn outside_budgets<'a>(live: &'a Live, new: &Account) -> Vec<(&'a str, Cents)> {
    live.performance
        .outside_budget
        .iter()
        .filter(|b| !new.campaigns.iter().any(|c| same_name(&c.name, &b.name)))
        .map(|b| (b.name.as_str(), b.daily))
        .collect()
}

/// Ad groups the reports show enabled in a campaign that the run being optimized does not have:
/// an older import left them serving next to this run's groups, competing for the same searches.
pub(crate) fn stray_groups<'a>(live: &'a Live, old: &Campaign) -> Vec<&'a str> {
    let known = |name: &str| {
        let ads = old.ad_groups.iter().map(|g| &g.name);
        let assets = old.asset_groups.iter().map(|g| &g.name);
        ads.chain(assets).any(|n| same_name(n, name))
    };
    let groups = live.performance.campaign(&old.name).map(|p| &p.ad_groups);
    groups
        .into_iter()
        .flatten()
        .filter(|g| g.live_status == Some(LiveStatus::Enabled) && !known(&g.name))
        .filter(|g| live.performance.scope.group_in(&old.name, &g.name))
        .map(|g| g.name.as_str())
        .collect()
}

/// The stray groups the new plan does not take back by name: paused like the ones it dropped.
pub(crate) fn stray_in<'a>(live: &'a Live, old: &Campaign, c: &'a Campaign) -> Vec<Dropped<'a>> {
    let kept = |name: &str| {
        let ads = c.ad_groups.iter().map(|g| &g.name);
        let assets = c.asset_groups.iter().map(|g| &g.name);
        ads.chain(assets).any(|n| same_name(n, name))
    };
    stray_groups(live, old)
        .into_iter()
        .filter(|name| !kept(name))
        .map(|name| match c.kind {
            CampaignKind::Search => Dropped::AdGroup { campaign: c, name },
            _ => Dropped::AssetGroup { campaign: c, name },
        })
        .collect()
}

/// The reports hold a keyword report: what it lists is the account's keywords, not the baseline.
fn has_keyword_report(live: &Live) -> bool {
    live.performance
        .reports
        .iter()
        .any(|r| r.kind == ReportKind::Keywords)
}

/// The keywords the live account serves in the ad group `g` of the baseline. With a keyword report
/// they are the enabled ones it lists, of every match type, Broad included: the baseline lacks
/// what auto-applied recommendations added, and lists what an import already paused or removed.
/// Without one, the baseline's keywords stand in. The baseline's spelling wins when both have it.
fn live_keywords<'a>(
    live: &'a Live,
    old: &'a Campaign,
    g: &'a AdGroup,
) -> Vec<(&'a str, ReportedMatch)> {
    if !has_keyword_report(live) {
        return g
            .keywords
            .iter()
            .map(|k| (k.text.as_str(), k.match_type.into()))
            .collect();
    }
    let reported = live
        .performance
        .campaign(&old.name)
        .and_then(|p| p.ad_groups.iter().find(|a| same_name(&a.name, &g.name)));
    let spelled = |text: &'a str, m: ReportedMatch| {
        g.keywords
            .iter()
            .find(|b| ReportedMatch::from(b.match_type) == m && same_name(&b.text, text))
            .map_or(text, |b| b.text.as_str())
    };
    reported
        .into_iter()
        .flat_map(|a| &a.keywords)
        .filter(|k| matches!(k.live_status, None | Some(LiveStatus::Enabled)))
        .filter_map(|k| Some((spelled(&k.text, k.match_type?), k.match_type?)))
        .collect()
}

/// The keywords report lists `k` as paused in this ad group and no enabled row for the same
/// keyword: the account does not serve it, and an import must not turn it back on. Like
/// `live_keywords`, a paused keyword is skipped there and gets no repeated Paused row.
pub(crate) fn paused_in_reports(
    live: &Live,
    campaign: &str,
    group: &str,
    k: &super::Keyword,
) -> bool {
    if !has_keyword_report(live) {
        return false;
    }
    let Some(perf) = live.performance.campaign(campaign) else {
        return false;
    };
    let m = ReportedMatch::from(k.match_type);
    let mut statuses = perf
        .ad_groups
        .iter()
        .filter(|a| same_name(&a.name, group))
        .flat_map(|a| &a.keywords)
        .filter(|r| r.match_type == Some(m) && same_name(&r.text, &k.text))
        .map(|r| r.live_status);
    let (mut paused, mut served) = (false, false);
    for status in statuses.by_ref() {
        match status {
            Some(LiveStatus::Paused) => paused = true,
            None | Some(LiveStatus::Enabled) => served = true,
            _ => {}
        }
    }
    paused && !served
}

/// The keywords report names `k` in no status at all in this ad group, while the base run exported
/// it: an earlier import never took it, and an import must not offer it again. A report with no
/// keyword row for the campaign (filtered to others) proves nothing, so it leaves `k` alone.
pub(crate) fn unimported_in_reports(
    live: &Live,
    campaign: &str,
    group: &str,
    k: &super::Keyword,
) -> bool {
    if !has_keyword_report(live) || !is_live(live, campaign) {
        return false;
    }
    let m = ReportedMatch::from(k.match_type);
    let proposed = baseline_campaign(live, campaign)
        .into_iter()
        .flat_map(|c| &c.ad_groups)
        .filter(|g| same_name(&g.name, group))
        .flat_map(|g| &g.keywords)
        .any(|b| ReportedMatch::from(b.match_type) == m && same_name(&b.text, &k.text));
    let Some(perf) = live.performance.campaign(campaign) else {
        return false;
    };
    let rows = |g: &&AdGroupPerf| same_name(&g.name, group);
    let listed_in_campaign = perf.ad_groups.iter().any(|g| !g.keywords.is_empty());
    let listed = perf
        .ad_groups
        .iter()
        .filter(rows)
        .flat_map(|g| &g.keywords)
        .any(|r| r.match_type == Some(m) && same_name(&r.text, &k.text));
    proposed && listed_in_campaign && !listed
}

/// The keywords of the new ad group `g` that `unimported_in_reports` leaves out, once each.
pub(crate) fn unimported_keywords<'a>(
    live: &Live,
    campaign: &str,
    g: &'a AdGroup,
) -> Vec<(&'a str, ReportedMatch)> {
    let mut seen = std::collections::BTreeSet::new();
    g.keywords
        .iter()
        .filter(|k| unimported_in_reports(live, campaign, &g.name, k))
        .map(|k| (k.text.as_str(), ReportedMatch::from(k.match_type)))
        .filter(|&(text, m)| seen.insert((normalize(text), m.label())))
        .collect()
}

/// Live keywords of a kept ad group that the new plan does not carry with the same text and match
/// type, once each.
pub(crate) fn gone_keywords<'a>(
    live: &'a Live,
    old: &'a Campaign,
    g: &'a AdGroup,
    kept: &AdGroup,
) -> Vec<(&'a str, ReportedMatch)> {
    let planned = |text: &str, m: ReportedMatch| {
        kept.keywords
            .iter()
            .any(|n| ReportedMatch::from(n.match_type) == m && same_name(&n.text, text))
    };
    let mut seen = std::collections::BTreeSet::new();
    live_keywords(live, old, g)
        .into_iter()
        .filter(|&(text, m)| !planned(text, m))
        .filter(|&(text, m)| seen.insert((normalize(text), m.label())))
        .collect()
}

fn dropped_in<'a>(
    live: &'a Live,
    old: &'a Campaign,
    (c, new_kit): (&'a Campaign, Option<&BrandKit>),
    guard: &Guardrails,
    out: &mut Vec<Dropped<'a>>,
) {
    for g in &old.ad_groups {
        let Some(kept) = c.ad_groups.iter().find(|n| same_name(&n.name, &g.name)) else {
            out.push(Dropped::AdGroup {
                campaign: c,
                name: &g.name,
            });
            continue;
        };
        out.extend(
            gone_keywords(live, old, g, kept)
                .into_iter()
                .map(|(text, match_type)| Dropped::Keyword {
                    campaign: c,
                    group: kept,
                    text,
                    match_type,
                }),
        );
        let replaced =
            new_kit.is_some_and(|k| replaced_rsa(g, live.baseline.brand_kit.as_ref(), kept, k));
        out.extend(search_ad_drops(live, old, (c, g), replaced, guard));
    }
    for g in &old.asset_groups {
        match c.asset_groups.iter().find(|n| same_name(&n.name, &g.name)) {
            None => out.push(Dropped::AssetGroup {
                campaign: c,
                name: &g.name,
            }),
            Some(kept) => out.extend(asset_ad_drop(live, (old, c), g, kept)),
        }
    }
}

/// What the import does to the ad of a kept App or Demand Gen group. The ads to pause are the
/// enabled ones the Ads report lists, not the baseline's, which can be on another page. They are
/// paused only when the plan rewrote the ad (`replaced_asset_ad`). A live ad that is the new ad
/// stays, and a plan that leaves the ad alone pauses nothing. On Demand Gen the Editor file
/// writes only an image ad, so a live video or carousel ad is not paused: it keeps serving and
/// goes to `kept`, and a group whose only live ads are of those types still gets an item with an
/// empty `live`, so the report can say they stay on.
fn asset_ad_drop<'a>(
    live: &'a Live,
    (old, c): (&'a Campaign, &'a Campaign),
    g: &'a AssetGroup,
    kept: &AssetGroup,
) -> Option<Dropped<'a>> {
    let reported = live_asset_ads(live, &old.name, &g.name);
    let (writable, kept_ads): (Vec<&AdPerf>, Vec<&AdPerf>) = reported
        .iter()
        .copied()
        .partition(|ad| editor_writes(c.kind, ad));
    let others: Vec<&AdPerf> = writable
        .into_iter()
        .filter(|ad| !is_new_asset_ad(ad, kept))
        .collect();
    let needed = reported.is_empty() || !others.is_empty() || !kept_ads.is_empty();
    let item = |live: Vec<&'a AdPerf>| Dropped::AssetAd {
        campaign: c,
        group: g,
        live,
        kept: kept_ads,
    };
    if replaced_asset_ad(c.kind, g, kept) {
        let edited = c.kind == CampaignKind::AppInstalls && app_ad_edited(live, &old.name, g);
        if edited || app_ad_hold(live, c.kind, &old.name, &g.name) {
            return Some(Dropped::AppAdHeld {
                campaign: c,
                group: g,
                edited,
            });
        }
        // Reports that list ads, all of them the new one: nothing is left to pause.
        return needed.then(|| item(others));
    }
    None
}

/// Whether the Editor file can write an ad of this type, so that the import can replace it. On
/// Demand Gen it writes only the image ad. An empty or unknown type counts as an image ad.
fn editor_writes(kind: CampaignKind, ad: &AdPerf) -> bool {
    kind != CampaignKind::DemandGen
        || editor_asset_ad_type(kind, &ad.ad_type) == "Demand Gen image ad"
}

/// The Editor `Ad type` of an App or Demand Gen ad. The labels for video and carousel ads are
/// not verified against a real export.
fn editor_asset_ad_type(kind: CampaignKind, reported: &str) -> &'static str {
    if kind != CampaignKind::DemandGen {
        return "App ad for installs";
    }
    let t = reported.to_lowercase();
    if t.contains("video") || t.contains("vídeo") {
        "Demand Gen video ad"
    } else if t.contains("carousel") || t.contains("carrossel") {
        "Demand Gen carousel ad"
    } else {
        "Demand Gen image ad"
    }
}

/// The ads of an App or Demand Gen group that serve, as the Ads report lists them.
fn live_asset_ads<'a>(live: &'a Live, campaign: &str, group: &str) -> Vec<&'a AdPerf> {
    let Some(perf) = live.performance.campaign(campaign) else {
        return Vec::new();
    };
    perf.ad_groups
        .iter()
        .filter(|a| same_name(&a.name, group))
        .flat_map(|a| a.serving_ads())
        .map(|(ad, _)| ad)
        .collect()
}

/// The live ad already is the ad the plan wants: same page and same texts, in any order.
fn is_new_asset_ad(ad: &AdPerf, new: &AssetGroup) -> bool {
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    let texts = |v: &[AdText]| sorted(v.iter().map(|t| normalize(&t.text)).collect());
    let own = |v: &[String]| sorted(v.iter().map(|t| normalize(t)).collect());
    page_key(&ad.final_url) == page_key(&new.final_url)
        && texts(&ad.headlines) == own(&new.headlines)
        && texts(&ad.descriptions) == own(&new.descriptions)
}

/// The live Demand Gen video ads in `kept` that were built from one of the `live` ads that the
/// import pauses: the same headlines and descriptions, in any order, and not empty. Editor matches
/// the pause by content, so the video ad is likely paused with its image ad.
pub(crate) fn dependent_videos<'a>(live: &[&AdPerf], kept: &[&'a AdPerf]) -> Vec<&'a AdPerf> {
    let texts = |v: &[AdText]| {
        let mut t: Vec<String> = v.iter().map(|t| normalize(&t.text)).collect();
        t.sort();
        t
    };
    let same_texts = |a: &AdPerf, b: &AdPerf| {
        texts(&a.headlines) == texts(&b.headlines)
            && texts(&a.descriptions) == texts(&b.descriptions)
    };
    kept.iter()
        .copied()
        .filter(|v| {
            !v.headlines.is_empty()
                && editor_asset_ad_type(CampaignKind::DemandGen, &v.ad_type)
                    == "Demand Gen video ad"
                && live.iter().any(|l| same_texts(l, v))
        })
        .collect()
}

/// A report ad is the ad the baseline exported when its headlines are the same, each with the
/// same pin, and, if the report lists descriptions, so are they. It must also run on the page the
/// group exported (`url`), unless the report has no URL for it. The Ads report has no path
/// columns, so paths cannot tell two ads apart. A report with no headline cannot tell: such an ad
/// is never the exported one, and it cannot be paused by content either. The pin columns are
/// unverified: if a real export lacks them, a pinned exported ad is not recognised and is named
/// as a live ad instead, which holds a rewrite rather than adding a fourth ad.
fn is_exported(ad: &AdPerf, exported: &MergedRsa, url: &str) -> bool {
    type Texts = BTreeSet<(String, Option<u8>)>;
    let shown = |v: &[AdText]| -> Texts { v.iter().map(|t| (normalize(&t.text), t.pin)).collect() };
    let own = |texts: &[String], pins: &[Option<u8>]| -> Texts {
        let pin = |i: usize| pins.get(i).copied().flatten();
        let at = texts.iter().enumerate();
        at.map(|(i, t)| (normalize(t), pin(i))).collect()
    };
    let page = |u: &str| crate::input::page_key(u);
    !ad.headlines.is_empty()
        && shown(&ad.headlines) == own(&exported.headlines, &exported.headline_pins)
        && (ad.descriptions.is_empty()
            || shown(&ad.descriptions) == own(&exported.descriptions, &exported.description_pins))
        && (ad.final_url.trim().is_empty() || page(&ad.final_url) == page(url))
}

/// What the report shows of the ads of a kept Search group, read once.
struct GroupAds<'a> {
    /// The ads that serve, one per ad.
    serving: Vec<&'a AdPerf>,
    exported: MergedRsa,
    /// The final URL the baseline group exported.
    url: String,
    /// The ads a `TrailingAd` finding names.
    trailing: Vec<String>,
    /// The exported ad is in the report and none of its rows serves.
    exported_paused: bool,
}

impl<'a> GroupAds<'a> {
    fn new(
        report: Option<&'a AdGroupPerf>,
        thin: Option<bool>,
        exported: MergedRsa,
        url: &str,
    ) -> Self {
        let serving: Vec<&AdPerf> = report
            .map(AdGroupPerf::serving_ads)
            .unwrap_or_default()
            .into_iter()
            .map(|(ad, _)| ad)
            .collect();
        let trailing = report
            .zip(thin)
            .map(|(r, thin)| r.ad_findings(thin))
            .into_iter()
            .flatten()
            .filter_map(|f| match f {
                AdFinding::TrailingAd { ad, .. } => Some(ad),
                _ => None,
            })
            .collect();
        let serves = serving.iter().any(|a| is_exported(a, &exported, url));
        let exported_paused =
            !serves && report.is_some_and(|r| r.ads.iter().any(|a| is_exported(a, &exported, url)));
        GroupAds {
            serving,
            exported,
            url: url.to_string(),
            trailing,
            exported_paused,
        }
    }

    fn is_exported(&self, ad: &AdPerf) -> bool {
        is_exported(ad, &self.exported, &self.url)
    }

    fn trails(&self, ad: &AdPerf) -> bool {
        ad_name(ad).is_some_and(|n| self.trailing.contains(&n))
    }

    fn exported_serves(&self) -> bool {
        self.serving.iter().any(|a| self.is_exported(a))
    }

    fn exported_trails(&self) -> bool {
        self.serving
            .iter()
            .any(|a| self.is_exported(a) && self.trails(a))
    }

    /// The serving ads that are not the exported one and that a `TrailingAd` names: the import
    /// pauses them. An ad with no headline in the report cannot be named by content.
    fn paused_others(&self) -> impl Iterator<Item = &'a AdPerf> + '_ {
        self.serving
            .iter()
            .copied()
            .filter(|a| !self.is_exported(a) && !a.headlines.is_empty() && self.trails(a))
    }
}

/// The ads of a kept Search group that the import touches. `replaced` is the new ad differing
/// from the exported one. Nothing is touched without an ads report for the group.
///
/// An enabled ad is paused only for a finding: the old ad when its texts ran Low (`Ad`) or a
/// `TrailingAd` names it, and any other serving ad a `TrailingAd` names (`LiveAd`). A rewrite
/// with no finding runs as a test (`AdTest`) next to the live ads, unless the group would then
/// hold more than `MAX_ENABLED_RSA` enabled ads: it is then held back (`AdHeld`), no ad is added
/// and none is paused. With `guardrails.rewrite_only_on_findings` it is held back in every group.
fn search_ad_drops<'a>(
    live: &'a Live,
    old: &'a Campaign,
    (c, g): (&'a Campaign, &'a AdGroup),
    replaced: bool,
    guard: &Guardrails,
) -> Vec<Dropped<'a>> {
    let kit = live.baseline.brand_kit.as_ref();
    let perf = live.performance.campaign(&old.name);
    let report = perf.and_then(|p| p.ad_groups.iter().find(|a| same_name(&a.name, &g.name)));
    let exported = merged_or_plain(&g.rsa, kit);
    let ads = GroupAds::new(report, perf.map(|p| p.thin), exported, &g.final_url);
    let mut out = Vec::new();
    if replaced {
        let ran_low = old_ad_ran_low_texts(live, old, g, kit);
        let only_findings = guard.rewrite_only_on_findings;
        out.extend(rewrite_drop(&ads, ran_low, (c, g), (kit, only_findings)));
    }
    out.extend(ads.paused_others().map(|ad| Dropped::LiveAd {
        campaign: c,
        group: g,
        ad,
    }));
    out
}

/// What the import does with a rewritten ad. The old ad is paused only for a finding on it. The
/// new ad is added only when the group, minus the ads this import pauses, has room for it, and,
/// with `only_findings`, only when there is a finding.
fn rewrite_drop<'a>(
    ads: &GroupAds,
    ran_low: bool,
    (c, g): (&'a Campaign, &'a AdGroup),
    (kit, only_findings): (Option<&'a BrandKit>, bool),
) -> Option<Dropped<'a>> {
    let finding = ran_low || ads.exported_trails();
    let freed = usize::from(finding && ads.exported_serves()) + ads.paused_others().count();
    let full = ads.serving.len() + 1 - freed > MAX_ENABLED_RSA;
    if full || (only_findings && !finding) {
        Some(Dropped::AdHeld {
            campaign: c,
            group: g,
            full,
        })
    } else if finding {
        Some(Dropped::Ad {
            campaign: c,
            group: g,
            kit,
        })
    } else if !ads.exported_paused {
        Some(Dropped::AdTest {
            campaign: c,
            group: g,
        })
    } else {
        None
    }
}

/// A report ad as the file would write it, to name the ad by its content.
pub(crate) fn live_rsa(ad: &AdPerf) -> MergedRsa {
    let texts = |v: &[AdText]| v.iter().map(|t| t.text.clone()).collect();
    let pins = |v: &[AdText]| v.iter().map(|t| t.pin).collect();
    MergedRsa {
        headlines: texts(&ad.headlines),
        descriptions: texts(&ad.descriptions),
        path1: None,
        path2: None,
        headline_pins: pins(&ad.headlines),
        description_pins: pins(&ad.descriptions),
    }
}

/// The ad as the file wrote it, with no brand kit when the baseline had none.
pub(crate) fn merged_or_plain(rsa: &Rsa, kit: Option<&BrandKit>) -> MergedRsa {
    let plain = BrandKit {
        headlines: Vec::new(),
        descriptions: Vec::new(),
        differentiators: Vec::new(),
    };
    merge_rsa(rsa, kit.unwrap_or(&plain))
}

/// The new ad of the group is not the one the baseline exported: Editor would add it and leave
/// the old one serving. A baseline group with no ad text has no ad to pause.
fn replaced_rsa(
    old: &AdGroup,
    old_kit: Option<&BrandKit>,
    new: &AdGroup,
    new_kit: &BrandKit,
) -> bool {
    let before = merged_or_plain(&old.rsa, old_kit);
    !before.headlines.is_empty()
        && (before != merge_rsa(&new.rsa, new_kit) || old.final_url != new.final_url)
}

/// The old ad carries a text Google rated Low after it ran: it is already judged bad, so the
/// import pauses it. Any other replaced ad runs as a test next to the new one. A thin campaign
/// has no findings, so its old ad is always tested.
fn old_ad_ran_low_texts(
    live: &Live,
    campaign: &Campaign,
    old: &AdGroup,
    old_kit: Option<&BrandKit>,
) -> bool {
    let Some(perf) = live.performance.campaign(&campaign.name) else {
        return false;
    };
    let ad = merged_or_plain(&old.rsa, old_kit);
    let in_ad = |t: &String| {
        let t = normalize(t);
        ad.headlines
            .iter()
            .chain(&ad.descriptions)
            .any(|a| normalize(a) == t)
    };
    perf.ad_groups
        .iter()
        .filter(|a| same_name(&a.name, &old.name))
        .flat_map(|a| a.ad_findings(perf.thin))
        .any(|f| matches!(f, AdFinding::LowAssets { texts } if texts.iter().any(in_ad)))
}

/// What an App or Demand Gen ad row of the file carries differs. Pictures are not in the file, so
/// a change of pictures alone changes nothing Editor imports.
fn replaced_asset_ad(kind: CampaignKind, old: &AssetGroup, new: &AssetGroup) -> bool {
    let texts = old.headlines != new.headlines || old.descriptions != new.descriptions;
    match kind {
        CampaignKind::AppInstalls => texts,
        CampaignKind::DemandGen => {
            texts || old.final_url != new.final_url || old.business_name != new.business_name
        }
        _ => false,
    }
}

/// The texts of an App ad group that Google rates Low after they ran, in a campaign with enough
/// data to judge. Empty when the reports have no such group.
pub(crate) fn low_texts(live: &Live, campaign: &str, group: &str) -> Vec<String> {
    let Some(perf) = live.performance.campaign(campaign).filter(|p| !p.thin) else {
        return Vec::new();
    };
    perf.ad_groups
        .iter()
        .filter(|a| same_name(&a.name, group))
        .flat_map(|a| a.ad_findings(false))
        .filter_map(|f| match f {
            AdFinding::LowAssets { texts } => Some(texts),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The App ad of a group is not worth a rewrite: the group converts (`AD_JUDGE_CONVERSIONS` or
/// more in the reports, in a campaign that is not thin), texts rated Low are its only finding and
/// no ad trails. The operator swaps those texts by hand. Any other finding, a trailing ad, still
/// lets the swap through. `guard_ran_assets` lets such a group keep its texts through `E40`.
pub(crate) fn app_ad_hold(live: &Live, kind: CampaignKind, campaign: &str, group: &str) -> bool {
    if kind != CampaignKind::AppInstalls || low_texts(live, campaign, group).is_empty() {
        return false;
    }
    let Some(perf) = live.performance.campaign(campaign) else {
        return false;
    };
    let groups: Vec<&AdGroupPerf> = perf
        .ad_groups
        .iter()
        .filter(|a| same_name(&a.name, group))
        .collect();
    let trailing = groups
        .iter()
        .flat_map(|a| a.ad_findings(false))
        .any(|f| matches!(f, AdFinding::TrailingAd { .. }));
    let conversions: f64 = groups.iter().map(|a| a.conversions()).sum();
    conversions >= AD_JUDGE_CONVERSIONS && !trailing
}

/// The live ad of an App group was changed in Google Ads after the baseline exported it. The
/// Assets report lists texts the ad serves now (paused and removed ones do not count): one of the
/// baseline's texts is gone from them and a text the baseline never had is there, which is what
/// a swap by hand leaves. A report that only omits some assets lists nothing new, so it is not an
/// edit.
fn app_ad_edited(live: &Live, campaign: &str, g: &AssetGroup) -> bool {
    let Some(perf) = live.performance.campaign(campaign) else {
        return false;
    };
    let serving: BTreeSet<String> = perf
        .ad_groups
        .iter()
        .filter(|a| same_name(&a.name, &g.name))
        .flat_map(|a| &a.assets)
        .filter(|a| !matches!(a.status, Some(LiveStatus::Paused | LiveStatus::Removed)))
        .filter(|a| is_text_asset(&a.kind))
        .map(|a| normalize(&a.text))
        .filter(|t| !t.is_empty())
        .collect();
    let ran: BTreeSet<String> = g
        .headlines
        .iter()
        .chain(&g.long_headlines)
        .chain(&g.descriptions)
        .map(|t| normalize(t))
        .collect();
    ran.iter().any(|t| !serving.contains(t)) && serving.iter().any(|t| !ran.contains(t))
}

/// An Assets report row of a headline or a description, in either language. Pictures and the
/// rest are not texts.
fn is_text_asset(kind: &str) -> bool {
    let kind = fold(kind);
    ["titul", "headline", "descri"]
        .iter()
        .any(|k| kind.contains(k))
}

impl Ctx<'_> {
    /// A campaign the plan keeps is one worth the money, so it is exported enabled even when it
    /// is paused in the account: the plan leaves out what should stay off, and the import pauses
    /// that. A campaign the account does not have yet follows `export.status`.
    fn status_of(&self, c: &Campaign) -> &'static str {
        let live = self.live.and_then(|l| l.performance.campaign(&c.name));
        match live.and_then(|p| p.live_status) {
            Some(LiveStatus::Enabled | LiveStatus::Paused) => ACTIVE,
            _ => self.status,
        }
    }

    /// The campaign is in the run only for some groups (`--only-group`): its own rows and its
    /// status are left out, so the import cannot change the campaign.
    fn group_only(&self, c: &Campaign) -> bool {
        self.live
            .is_some_and(|l| l.performance.scope.group_only(&c.name))
    }

    fn under(&self, c: &Campaign) -> Row {
        let row = Row::default().set("Campaign", &c.name);
        if self.group_only(c) {
            row
        } else {
            row.set("Campaign Status", self.status_of(c))
        }
    }

    /// Rows that pause what the live account has and the new account dropped. Editor never
    /// deletes on import: a missing row would leave the old entity serving.
    fn dropped(&self, new: &Account) -> Vec<Row> {
        let Some(live) = self.live else {
            return Vec::new();
        };
        let mut rows: Vec<Row> = dropped_items(live, &self.input.guardrails, new)
            .into_iter()
            .flat_map(|d| {
                vec![match d {
                    Dropped::Campaign { name } => Row::default()
                        .set("Campaign", name)
                        .set("Campaign Status", PAUSED),
                    Dropped::AdGroup { campaign, name } => self
                        .under(campaign)
                        .set("Ad Group", name)
                        .set("Ad Group Status", PAUSED),
                    Dropped::Keyword {
                        campaign,
                        group,
                        text,
                        match_type,
                    } => self
                        .keyword(campaign, group, text, match_type.label())
                        .set("Status", PAUSED),
                    Dropped::AssetGroup { campaign, name }
                        if campaign.kind == CampaignKind::PerformanceMax =>
                    {
                        self.under(campaign)
                            .set("Asset Group", name)
                            .set("Asset Group Status", PAUSED)
                    }
                    Dropped::AssetGroup { campaign, name } => self
                        .under(campaign)
                        .set("Ad Group", name)
                        .set("Ad Group Status", PAUSED),
                    Dropped::Ad {
                        campaign,
                        group,
                        kit,
                    } => self.rsa_row(
                        campaign,
                        group,
                        &group.final_url,
                        &merged_or_plain(&group.rsa, kit),
                        PAUSED,
                    ),
                    Dropped::AdTest { .. } | Dropped::AdHeld { .. } | Dropped::AppAdHeld { .. } => {
                        return Vec::new();
                    }
                    Dropped::LiveAd {
                        campaign,
                        group,
                        ad,
                    } => {
                        let url = if ad.final_url.is_empty() {
                            &group.final_url
                        } else {
                            &ad.final_url
                        };
                        self.rsa_row(campaign, group, url, &live_rsa(ad), PAUSED)
                    }
                    // Deferred to `PAUSE_FILE`: the new ad has no pictures until Editor attaches them.
                    Dropped::AssetAd { .. } => return Vec::new(),
                }]
            })
            .collect();
        rows.extend(outside_to_pause(live, new).into_iter().map(|name| {
            Row::default()
                .set("Campaign", name)
                .set("Campaign Status", PAUSED)
        }));
        // Only the budget: an empty status and type leave the rest of the campaign as it is.
        rows.extend(outside_budgets(live, new).into_iter().map(|(name, daily)| {
            Row::default()
                .set("Campaign", name)
                .set("Budget", money(daily))
                .set("Budget type", "Daily")
        }));
        rows
    }

    /// The Paused rows of the replaced App and Demand Gen ads, for `PAUSE_FILE`.
    fn deferred_pauses(&self, new: &Account) -> Vec<Row> {
        let Some(live) = self.live else {
            return Vec::new();
        };
        dropped_items(live, &self.input.guardrails, new)
            .into_iter()
            .filter_map(|d| match d {
                Dropped::AssetAd {
                    campaign,
                    group,
                    live,
                    kept,
                } => Some(self.asset_ad_pauses(campaign, group, (&live, &kept))),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn in_group(&self, c: &Campaign, group: &str) -> Row {
        self.under(c)
            .set("Ad Group", group)
            .set("Ad Group Status", ACTIVE)
    }

    fn campaign(&self, c: &Campaign) -> Row {
        let e = &self.input.export;
        let eu = if e.eu_political_ads {
            "Has EU political ads"
        } else {
            "Doesn't have EU political ads"
        };
        let row = self
            .under(c)
            .set("Campaign Type", c.kind.label())
            .set("Budget", money(c.daily_budget))
            .set("Budget type", "Daily")
            .set("EU political ads", eu);
        // A strategy the advertiser changed in Google Ads stays: an empty cell changes nothing.
        let by_hand = self
            .live
            .and_then(|l| l.performance.campaign(&c.name))
            .is_some_and(|p| p.bids_unlike(c.bid_strategy.label()));
        let row = if by_hand { row } else { bid_cells(row, c) };
        // Demand Gen targets language on its ad groups: Editor refuses it on the campaign.
        let row = if c.kind == CampaignKind::DemandGen {
            row
        } else {
            row.set("Languages", self.input.business.language_primary())
        };
        let suffix = e.url_suffix.replace("{mads_campaign}", &c.slug);
        match (c.kind, self.input.app_for(c.app_store)) {
            (CampaignKind::AppInstalls, Some(app)) => self.app_campaign(row, app),
            (CampaignKind::AppInstalls, None) => row,
            (CampaignKind::Search, _) => row
                .set("Networks", SEARCH_NETWORKS)
                .set("Final URL suffix", suffix),
            _ => row.set("Final URL suffix", suffix),
        }
    }

    /// The App columns: the store, and what the campaign optimizes for.
    fn app_campaign(&self, row: Row, app: &App) -> Row {
        let row = row
            .set("App campaign store", app.store_label())
            .set("App campaign package name", &app.id);
        if app.optimize_for != AppGoal::InAppActions {
            return row.set("Campaign optimization", "Installs");
        }
        let row = row
            .set("Campaign optimization", "In-app actions")
            .set("Conversion action", &app.conversion_action);
        match self.input.budget.target_cpa_in_app {
            Some(target) => row.set("Target CPA", money(target)),
            None => row,
        }
    }

    /// An ad group row with the bids every ad group of a real export carries.
    fn group_row(&self, c: &Campaign, group: &str, max_cpc: String) -> Row {
        self.in_group(c, group)
            .set("Max CPC", max_cpc)
            .set("Max CPM", MIN_BID)
            .set("Target CPV", MIN_BID)
            .set("Target CPM", MIN_BID)
            .set("Ad Group Type", "Standard")
    }

    /// One Location row per place. Demand Gen targets location on its ad groups: Editor refuses it
    /// on the campaign.
    fn locations(&self, c: &Campaign) -> Vec<Row> {
        let mut out = Vec::new();
        for place in &self.input.business.locations {
            let row = |r: Row| r.set("Location", place).set("Status", ACTIVE);
            if c.kind == CampaignKind::DemandGen {
                out.extend(
                    c.asset_groups
                        .iter()
                        .map(|g| row(self.in_group(c, &g.name))),
                );
            } else {
                out.push(row(self.under(c)));
            }
        }
        out
    }

    fn keyword(&self, c: &Campaign, ag: &AdGroup, text: &str, kind: &str) -> Row {
        self.in_group(c, &ag.name)
            .set("Keyword", text)
            .set("Criterion Type", kind)
            .set("Status", ACTIVE)
    }

    /// A campaign negative: Keyword and Criterion Type, Ad Group left empty.
    fn campaign_negative(&self, c: &Campaign, text: &str, kind: &str) -> Row {
        self.under(c)
            .set("Keyword", text)
            .set("Criterion Type", kind)
            .set("Status", ACTIVE)
    }

    fn search_group(&self, c: &Campaign, ag: &AdGroup, out: &mut Vec<Row>) {
        out.push(self.group_row(c, &ag.name, group_bid(c, ag)));
        for k in &ag.keywords {
            let left_out =
                (self.live).is_some_and(|l| unimported_in_reports(l, &c.name, &ag.name, k));
            if left_out {
                continue;
            }
            let mut row = self.keyword(c, ag, &k.text, criterion(k.match_type, false));
            if self
                .live
                .is_some_and(|l| paused_in_reports(l, &c.name, &ag.name, k))
            {
                row = row.set("Status", PAUSED);
            }
            out.push(row);
        }
        for n in &ag.negatives {
            let already_at_campaign = c
                .negatives
                .iter()
                .any(|cn| cn.match_type == n.match_type && same_name(&cn.text, &n.text));
            if already_at_campaign {
                continue;
            }
            out.push(self.keyword(c, ag, &n.text, criterion(n.match_type, true)));
        }
        let Some(kit) = self.kit else {
            return;
        };
        let key = (normalize(&c.name), normalize(&ag.name));
        if self.held.contains(&key) {
            return;
        }
        out.push(self.rsa_row(c, ag, &ag.final_url, &merge_rsa(&ag.rsa, kit), ACTIVE));
    }

    /// The ad row of an ad group. A paused one names the old ad by its content: Editor has no
    /// other key for it in an import file.
    fn rsa_row(&self, c: &Campaign, ag: &AdGroup, url: &str, ad: &MergedRsa, status: &str) -> Row {
        let mut row = self
            .in_group(c, &ag.name)
            .set("Final URL", url)
            .set("Ad type", "Responsive search ad")
            .numbered("Headline", 1, &ad.headlines)
            .numbered("Description", 1, &ad.descriptions)
            .set("Path 1", ad.path1.clone().unwrap_or_default())
            .set("Path 2", ad.path2.clone().unwrap_or_default());
        row = row
            .positions("Headline", &ad.headline_pins)
            .positions("Description", &ad.description_pins);
        row.set("Status", status)
    }

    /// App and Demand Gen: an ad group with one ad holding the texts.
    fn group_with_ad(&self, c: &Campaign, g: &AssetGroup, out: &mut Vec<Row>) {
        let mut group = self.group_row(c, &g.name, MIN_BID.into());
        if c.kind == CampaignKind::DemandGen {
            group = group.set("Languages", self.input.business.language_primary());
        }
        out.push(group);
        if !self
            .held
            .contains(&(normalize(&c.name), normalize(&g.name)))
        {
            out.push(self.asset_ad_row(c, g, ACTIVE));
        }
    }

    /// The rows that pause the ad of an App or Demand Gen group: one per live ad the Ads report
    /// lists, or the baseline's ad when the report lists none. No row when the only live ads are
    /// the `kept` ones, which the import leaves alone.
    fn asset_ad_pauses(
        &self,
        c: &Campaign,
        g: &AssetGroup,
        (live, kept): (&[&AdPerf], &[&AdPerf]),
    ) -> Vec<Row> {
        if live.is_empty() {
            return if kept.is_empty() {
                vec![self.asset_ad_row(c, g, PAUSED)]
            } else {
                Vec::new()
            };
        }
        live.iter()
            .map(|ad| self.live_asset_ad_row(c, g, ad))
            .collect()
    }

    /// A paused row for a live ad, with the page, type and texts the report shows. Editor has no
    /// ad id in an import file, so it matches the ad by this content.
    fn live_asset_ad_row(&self, c: &Campaign, g: &AssetGroup, ad: &AdPerf) -> Row {
        let texts = |v: &[AdText]| -> Vec<String> { v.iter().map(|t| t.text.clone()).collect() };
        let mut row = self
            .in_group(c, &g.name)
            .set("Ad type", editor_asset_ad_type(c.kind, &ad.ad_type))
            .numbered("Headline", 1, &texts(&ad.headlines))
            .numbered("Description", 1, &texts(&ad.descriptions))
            .set("Status", PAUSED);
        if c.kind == CampaignKind::DemandGen {
            let url = if ad.final_url.is_empty() {
                &g.final_url
            } else {
                &ad.final_url
            };
            row = row
                .set("Final URL", url)
                .set("Business name", &g.business_name);
        }
        row
    }

    /// The one ad of an App or Demand Gen ad group. A paused one names the old ad by its content.
    fn asset_ad_row(&self, c: &Campaign, g: &AssetGroup, status: &str) -> Row {
        let ad_type = match c.kind {
            CampaignKind::DemandGen => "Demand Gen image ad",
            _ => "App ad for installs",
        };
        let mut ad = self
            .in_group(c, &g.name)
            .set("Ad type", ad_type)
            .numbered("Headline", 1, &g.headlines)
            .numbered("Description", 1, &g.descriptions)
            .set("Status", status);
        if c.kind == CampaignKind::DemandGen {
            ad = ad
                .set("Final URL", &g.final_url)
                .set("Business name", &g.business_name);
        }
        ad
    }

    fn asset_group(&self, c: &Campaign, g: &AssetGroup) -> Row {
        self.under(c)
            .set("Asset Group", &g.name)
            .set("Asset Group Status", ACTIVE)
            .set("Final URL", &g.final_url)
            .set("Business name", &g.business_name)
            .numbered("Headline", 1, &g.headlines)
            .numbered("Long headline", 1, &g.long_headlines)
            .numbered("Description", 1, &g.descriptions)
    }

    /// Some App campaign of the account optimizes for an in-app action.
    fn has_in_app_goal(&self, account: &Account) -> bool {
        account.campaigns.iter().any(|c| {
            c.kind == CampaignKind::AppInstalls
                && self
                    .input
                    .app_for(c.app_store)
                    .is_some_and(|a| a.optimize_for == AppGoal::InAppActions)
        })
    }

    fn rows_of(&self, c: &Campaign) -> Vec<Row> {
        let mut out = Vec::new();
        if !self.group_only(c) {
            out.push(self.campaign(c));
        }
        if !self.group_only(c) || c.kind == CampaignKind::DemandGen {
            // A Demand Gen location is a row of its group, so it stays.
            out.extend(self.locations(c));
        }
        if c.kind == CampaignKind::Search && !self.group_only(c) {
            for n in &c.negatives {
                out.push(self.campaign_negative(
                    c,
                    &n.text,
                    campaign_negative_criterion(n.match_type),
                ));
            }
        }
        match c.kind {
            CampaignKind::Search => c
                .ad_groups
                .iter()
                .for_each(|ag| self.search_group(c, ag, &mut out)),
            CampaignKind::AppInstalls => c
                .asset_groups
                .iter()
                .for_each(|g| self.group_with_ad(c, g, &mut out)),
            CampaignKind::DemandGen => c
                .asset_groups
                .iter()
                .for_each(|g| self.group_with_ad(c, g, &mut out)),
            CampaignKind::PerformanceMax => {
                out.extend(c.asset_groups.iter().map(|g| self.asset_group(c, g)));
            }
        }
        out
    }
}

/// The bid strategy of a campaign row, and the CPC limit of a Search campaign on Maximize clicks.
fn bid_cells(row: Row, c: &Campaign) -> Row {
    let row = row.set("Bid Strategy Type", c.bid_strategy.label());
    match c.bid_strategy {
        BidStrategy::MaximizeClicks { max_cpc: Some(cap) } if c.kind == CampaignKind::Search => {
            row.set(CPC_CAP_COLUMN, money(cap))
        }
        _ => row,
    }
}

/// The Max CPC of a Search ad group. Maximize clicks sets bids itself, so the group carries the
/// placeholder every other format uses and Editor never sees a manual bid there.
fn group_bid(c: &Campaign, ag: &AdGroup) -> String {
    match c.bid_strategy {
        BidStrategy::MaximizeClicks { .. } => MIN_BID.into(),
        _ => money(ag.default_cpc),
    }
}

/// Quotes a field the way Editor does: when it holds a comma, a quote, a tab or a line break.
fn field(v: &str) -> String {
    if v.contains([',', '"', '\t', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// UTF-16 LE with a byte order mark, as Editor writes its exports.
fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

/// Every campaign of the account in one Editor import file. None for an empty account.
pub fn export_editor(input: &Input, account: &Account) -> Option<CsvFile> {
    export_editor_live(input, account, None)
}

/// The Editor file of an account that replaces a live one: campaigns already live keep their
/// status, and what the live account has that this one dropped is paused. The pause of a replaced
/// App or Demand Gen ad is not here: see `export_editor_pauses`.
pub fn export_editor_live(
    input: &Input,
    account: &Account,
    live: Option<&Live>,
) -> Option<CsvFile> {
    let (cols, main, _) = editor_parts(input, account, live)?;
    Some(editor_sheet(EDITOR_FILE, &cols, main))
}

/// The Paused rows of every replaced App or Demand Gen ad, in a second file with the columns of
/// the Editor file. The old ad stays enabled until the new one posts with its pictures, which
/// Editor does not take from a CSV. None when there is no such ad to pause.
pub fn export_editor_pauses(
    input: &Input,
    account: &Account,
    live: Option<&Live>,
) -> Option<CsvFile> {
    let (cols, _, deferred) = editor_parts(input, account, live)?;
    (!deferred.is_empty()).then(|| editor_sheet(PAUSE_FILE, &cols, deferred))
}

type EditorParts = (Vec<String>, Vec<Row>, Vec<Row>);

/// The header, the rows of `EDITOR_FILE` and the rows of `PAUSE_FILE`. The extra columns are
/// worked out from both sets, so the two files share one header.
fn editor_parts(input: &Input, account: &Account, live: Option<&Live>) -> Option<EditorParts> {
    if account.campaigns.is_empty() {
        return None;
    }
    let ctx = Ctx {
        input,
        kit: account.brand_kit.as_ref(),
        status: input.export.status.as_str(),
        live,
        held: live
            .map(|l| held_ads(l, &input.guardrails, account))
            .unwrap_or_default(),
    };
    let mut cols = editor_columns();
    if ctx.has_in_app_goal(account) {
        cols.extend(IN_APP_COLUMNS.map(String::from));
    }
    let main: Vec<Row> = account
        .campaigns
        .iter()
        .flat_map(|c| ctx.rows_of(c))
        .chain(ctx.dropped(account))
        .collect();
    let deferred = ctx.deferred_pauses(account);
    let all = || main.iter().chain(&deferred);
    if all().any(|r| r.0.contains_key(CPC_CAP_COLUMN)) {
        cols.push(CPC_CAP_COLUMN.into());
    }
    if all().any(|r| r.0.keys().any(|k| k.ends_with(" position"))) {
        cols.extend(position_columns());
    }
    Some((cols, main, deferred))
}

/// UTF-16 LE with a BOM, tab separated, LF. The same writer `editor_columns` feeds.
pub(crate) fn editor_sheet<S: std::borrow::Borrow<str>>(
    name: &'static str,
    cols: &[S],
    rows: impl IntoIterator<Item = Row>,
) -> CsvFile {
    let mut text = cols.join("\t");
    text.push('\n');
    for row in rows {
        let line: Vec<String> = cols
            .iter()
            .map(|col| field(row.0.get(col.borrow()).map_or("", String::as_str)))
            .collect();
        text.push_str(&line.join("\t"));
        text.push('\n');
    }
    CsvFile {
        name: name.to_string(),
        bytes: utf16le(&text),
    }
}

/// Reads an Editor file back: header and rows as column to value. For tests and tools.
pub fn read_editor(bytes: &[u8]) -> Result<Vec<BTreeMap<String, String>>, String> {
    let body = bytes
        .strip_prefix(&[0xFF, 0xFE])
        .ok_or("no UTF-16 LE byte order mark")?;
    if body.len() % 2 != 0 {
        return Err("odd number of UTF-16 bytes".into());
    }
    let (pairs, _) = body.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let text = String::from_utf16(&units).map_err(|e| e.to_string())?;
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(b'\t')
        .flexible(true)
        .from_reader(text.as_bytes());
    let header: Vec<String> = rdr
        .headers()
        .map_err(|e| e.to_string())?
        .iter()
        .map(String::from)
        .collect();
    rdr.records()
        .map(|r| {
            let r = r.map_err(|e| e.to_string())?;
            Ok(header
                .iter()
                .zip(r.iter())
                .filter(|(_, v)| !v.is_empty())
                .map(|(h, v)| (h.clone(), v.to_string()))
                .collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{AdGroup, BidStrategy, Intent, Pin, Rsa};
    use crate::perf::{AdGroupPerf, KeywordPerf, Live, LiveStatus, ReportFile};

    fn demand_gen() -> Campaign {
        Campaign {
            app_store: None,
            name: "Feed".into(),
            slug: "feed".into(),
            kind: CampaignKind::DemandGen,
            intent: Intent::Generic,
            daily_budget: Cents(5000),
            bid_strategy: BidStrategy::MaximizeClicks { max_cpc: None },
            rationale: String::new(),
            planned_ad_groups: vec![],
            ad_groups: vec![],
            asset_groups: vec![AssetGroup {
                name: "tintos".into(),
                final_url: "https://vinellu.com/app".into(),
                business_name: "Vinellu".into(),
                headlines: vec!["H".into()],
                long_headlines: vec![],
                descriptions: vec!["D".into()],
                search_themes: vec![],
                images: vec![],
            }],
            negatives: vec![],
            assets: None,
        }
    }

    #[test]
    fn demand_gen_targets_language_on_its_ad_groups_not_on_the_campaign() {
        // Editor: "campaign languages are not allowed when location and language targeting is at
        // the ad group level", which is how a Demand Gen campaign starts.
        let account = Account {
            brand_kit: None,
            campaigns: vec![demand_gen()],
        };
        let file = export_editor(&crate::testutil::input(), &account).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let campaign = rows
            .iter()
            .find(|r| r.contains_key("Campaign Type"))
            .unwrap();
        assert!(!campaign.contains_key("Languages"), "{campaign:?}");
        let group = rows
            .iter()
            .find(|r| r.contains_key("Ad Group Type"))
            .unwrap();
        assert_eq!(group.get("Languages").map(String::as_str), Some("pt"));
        assert_eq!(
            group.get("Max CPM").map(String::as_str),
            Some("0.01"),
            "no-bids warning"
        );
        let locations: Vec<_> = rows.iter().filter(|r| r.contains_key("Location")).collect();
        assert_eq!(locations.len(), 1);
        assert_eq!(
            locations[0].get("Ad Group").map(String::as_str),
            Some("tintos"),
            "Demand Gen targets location on the ad group too"
        );
    }

    fn app_campaign() -> Campaign {
        let mut c = demand_gen();
        c.name = "App".into();
        c.slug = "app".into();
        c.kind = CampaignKind::AppInstalls;
        c.bid_strategy = BidStrategy::MaximizeConversions;
        c
    }

    fn app_input(goal: crate::input::AppGoal, action: &str) -> Input {
        let mut input = crate::testutil::input();
        let mut app =
            crate::input::App::installs(crate::input::AppStore::GooglePlay, "com.example.app");
        app.optimize_for = goal;
        app.conversion_action = action.into();
        input.apps = vec![app];
        input
    }

    fn app_rows(input: &Input) -> (String, Vec<BTreeMap<String, String>>) {
        let account = Account {
            brand_kit: None,
            campaigns: vec![app_campaign()],
        };
        let file = export_editor(input, &account).unwrap();
        let text = String::from_utf16(
            &file.bytes[2..]
                .chunks(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let header = text.lines().next().unwrap().to_string();
        (header, read_editor(&file.bytes).unwrap())
    }

    #[test]
    fn an_app_campaign_optimizes_for_installs_by_default() {
        let (header, rows) = app_rows(&app_input(crate::input::AppGoal::Installs, ""));
        let campaign = rows
            .iter()
            .find(|r| r.contains_key("Campaign Type"))
            .unwrap();
        assert_eq!(
            campaign.get("Campaign optimization").map(String::as_str),
            Some("Installs")
        );
        assert!(!campaign.contains_key("Conversion action"));
        assert!(!campaign.contains_key("Target CPA"));
        assert_eq!(
            header,
            editor_columns().join("\t"),
            "the installs file keeps its columns"
        );
    }

    #[test]
    fn an_app_campaign_can_optimize_for_an_in_app_action() {
        let mut input = app_input(crate::input::AppGoal::InAppActions, "Sign up");
        input.budget.target_cpa_in_app = Some(Cents(1250));
        let (header, rows) = app_rows(&input);
        let campaign = rows
            .iter()
            .find(|r| r.contains_key("Campaign Type"))
            .unwrap();
        let get = |k: &str| campaign.get(k).map(String::as_str);
        assert_eq!(get("Campaign optimization"), Some("In-app actions"));
        assert_eq!(get("Conversion action"), Some("Sign up"));
        assert_eq!(get("Target CPA"), Some("12.50"));
        assert_eq!(get("App campaign package name"), Some("com.example.app"));
        assert_eq!(get("Bid Strategy Type"), Some("Maximize conversions"));
        assert!(header.starts_with(&editor_columns().join("\t")));
        assert!(header.contains("Conversion action") && header.contains("Target CPA"));
        let others = rows.iter().filter(|r| !r.contains_key("Campaign Type"));
        assert!(others.clone().all(|r| !r.contains_key("Conversion action")));
        assert!(others.clone().all(|r| !r.contains_key("Target CPA")));
        assert!(others.count() > 0);
    }

    #[test]
    fn an_in_app_campaign_without_a_target_writes_no_target() {
        let (_, rows) = app_rows(&app_input(crate::input::AppGoal::InAppActions, "Sign up"));
        let campaign = rows
            .iter()
            .find(|r| r.contains_key("Campaign Type"))
            .unwrap();
        assert_eq!(
            campaign.get("Conversion action").map(String::as_str),
            Some("Sign up")
        );
        assert!(!campaign.contains_key("Target CPA"));
    }

    #[test]
    fn every_location_gets_its_own_row() {
        let mut input = crate::testutil::input();
        input.business.locations = vec![
            "Belo Horizonte,State of Minas Gerais,Brazil".into(),
            "Sao Paulo,State of Sao Paulo,Brazil".into(),
        ];
        let account = Account {
            brand_kit: None,
            campaigns: vec![
                demand_gen(),
                search("Rota", &[("bh-sp", &["onibus bh sp"])]),
            ],
        };
        let file = export_editor(&input, &account).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let places = |campaign: &str| -> Vec<String> {
            rows.iter()
                .filter(|r| r.get("Campaign").map(String::as_str) == Some(campaign))
                .filter_map(|r| r.get("Location").cloned())
                .collect()
        };
        assert_eq!(places("Feed"), input.business.locations);
        assert_eq!(places("Rota"), input.business.locations);
    }

    fn search(name: &str, groups: &[(&str, &[&str])]) -> Campaign {
        Campaign {
            app_store: None,
            name: name.into(),
            slug: crate::input::slugify(name),
            kind: CampaignKind::Search,
            intent: Intent::Generic,
            daily_budget: Cents(5000),
            bid_strategy: BidStrategy::ManualCpc,
            rationale: String::new(),
            planned_ad_groups: vec![],
            ad_groups: groups
                .iter()
                .map(|(g, kws)| AdGroup {
                    main_keyword: String::new(),
                    name: (*g).into(),
                    default_cpc: Cents(120),
                    cpc_rationale: String::new(),
                    final_url: "https://vinellu.com/app".into(),
                    keywords: kws
                        .iter()
                        .map(|k| super::super::Keyword {
                            text: (*k).into(),
                            match_type: MatchType::Phrase,
                        })
                        .collect(),
                    negatives: vec![],
                    rsa: Default::default(),
                })
                .collect(),
            asset_groups: vec![],
            negatives: vec![],
            assets: None,
        }
    }

    fn live(baseline: Vec<Campaign>, status: &[(&str, LiveStatus)]) -> Live {
        let mut performance = crate::perf::Performance::default();
        for (name, s) in status {
            performance.campaigns.push(crate::perf::CampaignPerf {
                name: (*name).into(),
                live_status: Some(*s),
                ..Default::default()
            });
        }
        Live {
            baseline: Account {
                brand_kit: None,
                campaigns: baseline,
            },
            performance,
        }
    }

    fn row(
        rows: &[BTreeMap<String, String>],
        pick: impl Fn(&BTreeMap<String, String>) -> bool,
    ) -> Option<&BTreeMap<String, String>> {
        rows.iter().find(|r| pick(r))
    }

    #[test]
    fn locked_networks_keep_search_on_google_search_whatever_the_account_reports() {
        use crate::perf::{Network, NetworkPerf};
        let old = vec![search("Acme - Search", &[("plans", &["acme plans"])])];
        let new = Account {
            brand_kit: None,
            campaigns: old.clone(),
        };
        let mut base = live(old, &[("Acme - Search", LiveStatus::Enabled)]);
        base.performance.campaigns[0].networks = [Network::SearchPartners, Network::Display]
            .map(|network| NetworkPerf {
                network,
                cost_share_pct: Some(40.0),
                conversions_share_pct: None,
                ctr_pct: None,
            })
            .to_vec();
        let mut input = crate::testutil::input();
        input.guardrails.lock_networks = true;
        let file = export_editor_live(&input, &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let networks: Vec<&str> = rows
            .iter()
            .filter_map(|r| r.get("Networks").map(String::as_str))
            .filter(|n| !n.is_empty())
            .collect();
        assert_eq!(networks, [SEARCH_NETWORKS], "{networks:?}");
        assert!(
            !networks
                .iter()
                .any(|n| n.contains("Partners") || n.contains("Display"))
        );
    }

    fn capped(cap: Option<Cents>) -> Account {
        let mut c = search("Acme - Search", &[("plans", &["acme plans"])]);
        c.bid_strategy = BidStrategy::MaximizeClicks { max_cpc: cap };
        Account {
            brand_kit: None,
            campaigns: vec![c, search("Acme - Brand", &[("brand", &["acme"])])],
        }
    }

    #[test]
    fn a_search_maximize_clicks_campaign_writes_its_cap_and_no_group_bid() {
        let file = export_editor(&crate::testutil::input(), &capped(Some(Cents(120)))).unwrap();
        assert!(header_of(&file).contains(&"Max CPC Bid Limit".to_string()));
        let rows = read_editor(&file.bytes).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let campaign = row(&rows, |r| {
            get(r, "Campaign") == "Acme - Search" && !get(r, "Budget").is_empty()
        })
        .expect("campaign row");
        assert_eq!(get(campaign, "Bid Strategy Type"), "Maximize clicks");
        assert_eq!(get(campaign, "Max CPC Bid Limit"), "1.20");
        let group = row(&rows, |r| {
            get(r, "Campaign") == "Acme - Search" && !get(r, "Ad Group Type").is_empty()
        })
        .expect("group row");
        assert_eq!(get(group, "Max CPC"), "0.01");
        let keywords = rows
            .iter()
            .filter(|r| get(r, "Campaign") == "Acme - Search" && r.contains_key("Keyword"));
        assert!(keywords.count() > 0);
        assert!(
            rows.iter()
                .filter(|r| r.contains_key("Keyword"))
                .all(|r| !r.contains_key("Max CPC")),
            "a keyword row carries no bid"
        );
        let other = row(&rows, |r| {
            get(r, "Campaign") == "Acme - Brand" && !get(r, "Ad Group Type").is_empty()
        })
        .expect("manual group row");
        assert_eq!(get(other, "Max CPC"), "1.20", "manual_cpc keeps its bid");
        let other_campaign = row(&rows, |r| {
            get(r, "Campaign") == "Acme - Brand" && !get(r, "Budget").is_empty()
        })
        .expect("manual campaign row");
        assert!(!other_campaign.contains_key("Max CPC Bid Limit"));
    }

    #[test]
    fn the_cap_column_exists_only_when_a_campaign_has_a_cap() {
        let input = crate::testutil::input();
        for account in [
            capped(None),
            Account {
                brand_kit: None,
                campaigns: vec![search("Acme - Brand", &[("brand", &["acme"])])],
            },
        ] {
            let file = export_editor(&input, &account).unwrap();
            assert_eq!(header_of(&file), editor_columns());
        }
        let uncapped = export_editor(&input, &capped(None)).unwrap();
        let rows = read_editor(&uncapped.bytes).unwrap();
        let group = rows
            .iter()
            .find(|r| {
                r.get("Campaign").map(String::as_str) == Some("Acme - Search")
                    && r.contains_key("Ad Group Type")
            })
            .unwrap();
        assert_eq!(group.get("Max CPC").map(String::as_str), Some("0.01"));
    }

    #[test]
    fn a_cap_is_left_empty_when_the_live_strategy_was_changed_by_hand() {
        let new = capped(Some(Cents(120)));
        let mut base = live(
            new.campaigns.clone(),
            &[
                ("Acme - Search", LiveStatus::Enabled),
                ("Acme - Brand", LiveStatus::Enabled),
            ],
        );
        base.performance.campaigns[0].bid_strategy = "Maximize conversions".into();
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let campaign = row(&rows, |r| {
            r.get("Campaign").map(String::as_str) == Some("Acme - Search")
                && r.contains_key("Budget")
        })
        .expect("campaign row");
        assert!(!campaign.contains_key("Bid Strategy Type"), "{campaign:?}");
        assert!(!campaign.contains_key("Max CPC Bid Limit"), "{campaign:?}");
    }

    #[test]
    fn a_bid_strategy_changed_by_hand_is_left_as_it_is() {
        let old = vec![
            search("Catalogo", &[("tintos", &["malbec"])]),
            search("Marca", &[("marca", &["vinellu"])]),
        ];
        let new = Account {
            brand_kit: None,
            campaigns: old.clone(),
        };
        let mut base = live(
            old,
            &[
                ("Catalogo", LiveStatus::Enabled),
                ("Marca", LiveStatus::Enabled),
            ],
        );
        base.performance.campaigns[0].bid_strategy = "Maximizar as conversões".into();
        base.performance.campaigns[1].bid_strategy = "CPC manual".into();
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let strategy = |name: &str| {
            let r = row(&rows, |r| {
                get(r, "Campaign") == name && !get(r, "Budget").is_empty()
            })
            .expect("campaign row");
            get(r, "Bid Strategy Type")
        };
        assert_eq!(
            strategy("Catalogo"),
            "",
            "Editor keeps what the account has"
        );
        assert_eq!(strategy("Marca"), "Manual CPC");
    }

    #[test]
    fn a_group_of_an_older_import_still_serving_is_paused() {
        let old = vec![search("Catalogo", &[("tintos", &["malbec"])])];
        let new = Account {
            brand_kit: None,
            campaigns: vec![search(
                "Catalogo",
                &[("tintos", &["malbec"]), ("volta", &["merlot"])],
            )],
        };
        let mut base = live(old, &[("Catalogo", LiveStatus::Enabled)]);
        let group = |name: &str, s: LiveStatus| crate::perf::AdGroupPerf {
            name: name.into(),
            live_status: Some(s),
            ..Default::default()
        };
        base.performance.campaigns[0].ad_groups = vec![
            group("tintos", LiveStatus::Enabled),
            group("Antigo", LiveStatus::Enabled),
            group("Volta", LiveStatus::Enabled),
            group("parado", LiveStatus::Paused),
            group("morto", LiveStatus::Removed),
        ];
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let status = |name: &str| -> Vec<String> {
            rows.iter()
                .filter(|r| get(r, "Ad Group") == name && get(r, "Keyword").is_empty())
                .map(|r| get(r, "Ad Group Status"))
                .collect()
        };
        assert_eq!(status("Antigo"), ["Paused"]);
        assert!(status("parado").is_empty() && status("morto").is_empty());
        assert!(
            !status("Volta").contains(&"Paused".to_string()) && status("Volta").is_empty(),
            "the new plan took the name back: only its own rows, as `volta`"
        );
    }

    #[test]
    fn what_the_new_account_drops_is_paused() {
        let old = vec![
            search(
                "Catalogo",
                &[
                    ("tintos", &["malbec", "merlot"]),
                    ("brancos", &["chardonnay"]),
                ],
            ),
            search("Antiga", &[("g", &["x"])]),
            demand_gen(),
        ];
        let mut feed = demand_gen();
        feed.asset_groups.clear();
        let new = Account {
            brand_kit: None,
            campaigns: vec![search("Catalogo", &[("tintos", &["malbec"])]), feed],
        };
        let base = live(
            old,
            &[
                ("Catalogo", LiveStatus::Enabled),
                ("Antiga", LiveStatus::Enabled),
                ("Feed", LiveStatus::Paused),
            ],
        );
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let paused_kw = row(&rows, |r| get(r, "Keyword") == "merlot").expect("merlot row");
        assert_eq!(get(paused_kw, "Status"), "Paused");
        assert_eq!(get(paused_kw, "Criterion Type"), "Phrase");
        let kept_kw = row(&rows, |r| get(r, "Keyword") == "malbec").unwrap();
        assert_eq!(get(kept_kw, "Status"), "Enabled");
        let group = row(&rows, |r| get(r, "Ad Group") == "brancos").expect("brancos row");
        assert_eq!(get(group, "Ad Group Status"), "Paused");
        assert!(
            row(&rows, |r| get(r, "Keyword") == "chardonnay").is_none(),
            "pausing the group is enough"
        );
        let campaign = row(&rows, |r| get(r, "Campaign") == "Antiga").expect("Antiga row");
        assert_eq!(get(campaign, "Campaign Status"), "Paused");
        assert_eq!(
            rows.iter()
                .filter(|r| get(r, "Campaign") == "Antiga")
                .count(),
            1
        );
        let tintos = row(&rows, |r| {
            get(r, "Ad Group") == "tintos" && get(r, "Campaign") == "Feed"
        })
        .expect("asset group row");
        assert_eq!(get(tintos, "Ad Group Status"), "Paused");
    }

    #[test]
    fn only_campaigns_the_reports_show_live_get_paused_rows() {
        let old = vec![
            search("Nunca importada", &[("g", &["x"])]),
            search("Removida", &[("g", &["x"])]),
        ];
        let new = Account {
            brand_kit: None,
            campaigns: vec![search("Catalogo", &[("tintos", &["malbec"])])],
        };
        let base = live(old, &[("Removida", LiveStatus::Removed)]);
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        for name in ["Nunca importada", "Removida"] {
            assert!(
                !rows
                    .iter()
                    .any(|r| r.get("Campaign").map(String::as_str) == Some(name)),
                "{name} must not be written: Editor would create it"
            );
        }
    }

    #[test]
    fn a_paused_live_campaign_the_plan_keeps_is_enabled() {
        let new = Account {
            brand_kit: None,
            campaigns: vec![search("Catalogo", &[("tintos", &["malbec"])])],
        };
        let base = live(
            vec![search("Catalogo", &[("tintos", &["malbec"])])],
            &[("catalogo", LiveStatus::Paused)],
        );
        let file = export_editor_live(&crate::testutil::input(), &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let statuses: Vec<_> = rows
            .iter()
            .filter(|r| r.get("Campaign").map(String::as_str) == Some("Catalogo"))
            .filter_map(|r| r.get("Campaign Status"))
            .collect();
        assert!(!statuses.is_empty());
        assert!(statuses.iter().all(|s| *s == "Enabled"), "{statuses:?}");
    }

    #[test]
    fn campaigns_already_live_keep_their_status() {
        let input = crate::testutil::input();
        assert_eq!(input.export.status.as_str(), "Paused");
        let new = Account {
            brand_kit: None,
            campaigns: vec![
                search("Catalogo", &[("tintos", &["malbec"])]),
                search("Nova", &[("g", &["x"])]),
            ],
        };
        let base = live(
            vec![search("Catalogo", &[("tintos", &["malbec"])])],
            &[("catalogo", LiveStatus::Enabled)],
        );
        let file = export_editor_live(&input, &new, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let status = |c: &str| {
            rows.iter()
                .filter(|r| r.get("Campaign").map(String::as_str) == Some(c))
                .map(|r| r.get("Campaign Status").cloned().unwrap_or_default())
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            status("Catalogo").into_iter().collect::<Vec<_>>(),
            ["Enabled"]
        );
        assert_eq!(
            status("Nova").into_iter().collect::<Vec<_>>(),
            ["Paused"],
            "new campaigns follow export.status"
        );
    }

    #[test]
    fn campaigns_outside_the_run_are_paused_only_when_the_flag_named_them() {
        let catalogo = || search("Catalogo", &[("tintos", &["malbec"])]);
        let new = Account {
            brand_kit: None,
            campaigns: vec![catalogo()],
        };
        let mut base = live(vec![catalogo()], &[("catalogo", LiveStatus::Enabled)]);
        let outside = |name: &str, status| crate::perf::OutsideCampaign {
            name: name.into(),
            live_status: Some(status),
            ..Default::default()
        };
        base.performance.outside = vec![
            outside("Antiga", LiveStatus::Enabled),
            outside("Removida", LiveStatus::Removed),
            outside("Pausada", LiveStatus::Paused),
            outside("Outra", LiveStatus::Enabled),
        ];
        let others = |base: &Live| -> Vec<(String, String)> {
            let file = export_editor_live(&crate::testutil::input(), &new, Some(base)).unwrap();
            read_editor(&file.bytes)
                .unwrap()
                .into_iter()
                .filter(|r| r.get("Campaign").map(String::as_str) != Some("Catalogo"))
                .map(|r| {
                    let get = |k: &str| r.get(k).cloned().unwrap_or_default();
                    (get("Campaign"), get("Campaign Status"))
                })
                .collect()
        };
        assert!(others(&base).is_empty(), "no flag, no row");
        // The run never names a removed or paused campaign, and one of the run is not outside it.
        base.performance.pause_outside_run = vec![
            "Antiga".into(),
            "Removida".into(),
            "Pausada".into(),
            "Catalogo".into(),
        ];
        assert_eq!(
            others(&base),
            [("Antiga".to_string(), "Paused".to_string())]
        );
    }

    #[test]
    fn an_outside_campaign_with_a_planned_budget_gets_a_budget_only_row() {
        let catalogo = || search("Catalogo", &[("tintos", &["malbec"])]);
        let new = Account {
            brand_kit: None,
            campaigns: vec![catalogo()],
        };
        let mut base = live(vec![catalogo()], &[("catalogo", LiveStatus::Enabled)]);
        base.performance.outside = vec![crate::perf::OutsideCampaign {
            name: "Antiga".into(),
            live_status: Some(LiveStatus::Enabled),
            budget: Some(145.71),
            ..Default::default()
        }];
        base.performance.outside_budget = vec![crate::perf::OutsideBudget {
            name: "Antiga".into(),
            daily: Cents(1500),
        }];
        let rows = |new: &Account| {
            let file = export_editor_live(&crate::testutil::input(), new, Some(&base)).unwrap();
            read_editor(&file.bytes)
                .unwrap()
                .into_iter()
                .filter(|r| r.get("Campaign").map(String::as_str) == Some("Antiga"))
                .collect::<Vec<_>>()
        };
        let found = rows(&new);
        assert_eq!(found.len(), 1, "{found:?}");
        let cells: Vec<(&str, &str)> = found[0]
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            cells,
            [
                ("Budget", "15.00"),
                ("Budget type", "Daily"),
                ("Campaign", "Antiga")
            ]
        );

        // A plan that takes the name over writes the budget of the plan, not this row.
        let taken = Account {
            brand_kit: None,
            campaigns: vec![catalogo(), search("antiga", &[("g", &["k"])])],
        };
        let found = rows(&taken);
        assert!(
            found
                .iter()
                .all(|r| r.get("Budget").is_none_or(|b| b != "15.00")),
            "{found:?}"
        );
    }

    fn kperf(text: &str, m: ReportedMatch, status: Option<LiveStatus>) -> KeywordPerf {
        KeywordPerf {
            not_serving: false,
            text: text.into(),
            match_type: Some(m),
            live_status: status,
            status_reasons: String::new(),
            signals: vec![],
            max_cpc: None,
            quality_score: None,
            first_page_bid: None,
            top_of_page_bid: None,
            metrics: Default::default(),
        }
    }

    /// The reports of `base` hold a keyword report listing `keywords` in the first campaign.
    fn with_keyword_report(base: &mut Live, group: &str, keywords: Vec<KeywordPerf>) {
        base.performance.reports.push(ReportFile {
            file: "keywords.csv".into(),
            kind: ReportKind::Keywords,
            rows: keywords.len(),
            window: None,
        });
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: group.into(),
            keywords,
            ..Default::default()
        }];
    }

    fn keyword(text: &str, match_type: MatchType) -> super::super::Keyword {
        super::super::Keyword {
            text: text.into(),
            match_type,
        }
    }

    /// `(keyword, criterion type)` of every keyword row the import pauses, sorted.
    fn paused_keywords(new: &Account, base: &Live) -> Vec<(String, String)> {
        let file = export_editor_live(&crate::testutil::input(), new, Some(base)).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let mut out: Vec<(String, String)> = read_editor(&file.bytes)
            .unwrap()
            .iter()
            .filter(|r| !get(r, "Keyword").is_empty() && get(r, "Status") == "Paused")
            .map(|r| (get(r, "Keyword"), get(r, "Criterion Type")))
            .collect();
        out.sort();
        out
    }

    /// `Catalogo` / `tintos` of the baseline holds `malbec` and `merlot` as Phrase. The new plan
    /// keeps `malbec` as Phrase and Exact and drops `merlot`.
    fn kept_group_setup() -> (Account, Live) {
        let mut old = search("Catalogo", &[("tintos", &["malbec", "merlot"])]);
        old.ad_groups[0]
            .keywords
            .push(keyword("malbec", MatchType::Exact));
        let mut new = search("Catalogo", &[("tintos", &["malbec"])]);
        new.ad_groups[0]
            .keywords
            .push(keyword("malbec", MatchType::Exact));
        let base = live(vec![old], &[("Catalogo", LiveStatus::Enabled)]);
        let new = Account {
            brand_kit: None,
            campaigns: vec![new],
        };
        (new, base)
    }

    #[test]
    fn without_a_keyword_report_the_baseline_decides_and_broad_is_not_seen() {
        let (new, mut base) = kept_group_setup();
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            keywords: vec![kperf(
                "malbec",
                ReportedMatch::Broad,
                Some(LiveStatus::Enabled),
            )],
            ..Default::default()
        }];
        assert_eq!(
            paused_keywords(&new, &base),
            [("merlot".to_string(), "Phrase".to_string())]
        );
    }

    #[test]
    fn a_broad_keyword_the_plan_cannot_keep_is_paused_and_planned_ones_are_not() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("malbec", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("malbec", ReportedMatch::Exact, Some(LiveStatus::Enabled)),
                kperf("malbec", ReportedMatch::Broad, Some(LiveStatus::Enabled)),
                kperf("syrah tinto", ReportedMatch::Broad, None),
            ],
        );
        assert_eq!(
            paused_keywords(&new, &base),
            [
                ("malbec".to_string(), "Broad".to_string()),
                ("syrah tinto".to_string(), "Broad".to_string()),
            ],
            "the planned Phrase and Exact of malbec stay enabled"
        );
    }

    #[test]
    fn a_keyword_absent_from_the_keyword_report_is_not_paused() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("malbec", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("malbec", ReportedMatch::Exact, Some(LiveStatus::Enabled)),
            ],
        );
        assert!(
            paused_keywords(&new, &base).is_empty(),
            "merlot is gone live already: a Paused row would make Editor report a post error"
        );
    }

    /// `Catalogo` / `tintos` of the baseline exported `malbec`, `merlot` and `syrah` as Phrase.
    fn unimported_setup(plan: &[&str]) -> (Account, Live) {
        let old = search("Catalogo", &[("tintos", &["malbec", "merlot", "syrah"])]);
        let new = search("Catalogo", &[("tintos", plan)]);
        let base = live(vec![old], &[("Catalogo", LiveStatus::Enabled)]);
        let new = Account {
            brand_kit: None,
            campaigns: vec![new],
        };
        (new, base)
    }

    fn phrase(text: &str, status: LiveStatus) -> KeywordPerf {
        kperf(text, ReportedMatch::Phrase, Some(status))
    }

    #[test]
    fn a_keyword_the_report_never_lists_is_left_out_and_listed_ones_are_written() {
        let (new, mut base) = unimported_setup(&["malbec", "merlot", "syrah"]);
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                phrase("Malbec", LiveStatus::Enabled),
                phrase("syrah", LiveStatus::Paused),
            ],
        );
        let rows = keyword_status(&new, &base);
        let found: Vec<(&str, &str)> = rows.iter().map(|r| (r.0.as_str(), r.2.as_str())).collect();
        assert_eq!(
            found,
            [("malbec", "Enabled"), ("syrah", "Paused")],
            "{rows:?}"
        );
    }

    #[test]
    fn a_keyword_new_in_the_plan_is_written_even_when_the_report_lacks_it() {
        let (new, mut base) = unimported_setup(&["malbec", "merlot", "cabernet"]);
        with_keyword_report(
            &mut base,
            "tintos",
            vec![phrase("malbec", LiveStatus::Enabled)],
        );
        let rows = keyword_status(&new, &base);
        let found: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(found, ["cabernet", "malbec"], "{rows:?}");
    }

    #[test]
    fn without_a_keyword_report_every_planned_keyword_is_written() {
        let (new, base) = unimported_setup(&["malbec", "merlot", "syrah"]);
        assert_eq!(keyword_status(&new, &base).len(), 3);
    }

    #[test]
    fn a_keyword_the_report_lists_as_removed_is_still_written() {
        let (new, mut base) = unimported_setup(&["malbec", "merlot", "syrah"]);
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                phrase("malbec", LiveStatus::Enabled),
                phrase("merlot", LiveStatus::Removed),
            ],
        );
        let rows = keyword_status(&new, &base);
        let found: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(found, ["malbec", "merlot"], "{rows:?}");
    }

    #[test]
    fn a_dropped_keyword_still_enabled_in_the_report_is_paused_once() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("Merlot", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("merlot", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("merlot", ReportedMatch::Exact, Some(LiveStatus::Paused)),
                kperf("tannat", ReportedMatch::Exact, Some(LiveStatus::Removed)),
            ],
        );
        assert_eq!(
            paused_keywords(&new, &base),
            [("merlot".to_string(), "Phrase".to_string())],
            "the baseline spelling is used, a paused or removed keyword gets no row"
        );
    }

    /// `(keyword, criterion type, status)` of every keyword row of the Editor file, sorted.
    fn keyword_status(new: &Account, base: &Live) -> Vec<(String, String, String)> {
        let file = export_editor_live(&crate::testutil::input(), new, Some(base)).unwrap();
        let get = |r: &BTreeMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let mut out: Vec<_> = read_editor(&file.bytes)
            .unwrap()
            .iter()
            .filter(|r| {
                !get(r, "Keyword").is_empty() && !get(r, "Criterion Type").contains("Negative")
            })
            .map(|r| {
                (
                    get(r, "Keyword"),
                    get(r, "Criterion Type"),
                    get(r, "Status"),
                )
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_keyword_paused_in_the_report_is_not_reenabled_by_the_plan() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("malbec", ReportedMatch::Phrase, Some(LiveStatus::Paused)),
                kperf("malbec", ReportedMatch::Exact, Some(LiveStatus::Enabled)),
                kperf("merlot", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
            ],
        );
        let rows = keyword_status(&new, &base);
        let status = |kind: &str| {
            rows.iter()
                .filter(|(k, c, _)| k == "malbec" && c == kind)
                .map(|(_, _, s)| s.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(status("Phrase"), ["Paused"], "{rows:?}");
        assert_eq!(status("Exact"), ["Enabled"], "{rows:?}");
    }

    #[test]
    fn a_keyword_paused_in_the_report_and_dropped_gets_no_pause_row() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("malbec", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("malbec", ReportedMatch::Exact, Some(LiveStatus::Enabled)),
                kperf("merlot", ReportedMatch::Phrase, Some(LiveStatus::Paused)),
            ],
        );
        assert!(paused_keywords(&new, &base).is_empty());
        assert!(
            !dropped_items(&base, &Guardrails::default(), &new)
                .iter()
                .any(|d| matches!(d, Dropped::Keyword { .. }))
        );
    }

    #[test]
    fn an_enabled_keyword_the_plan_drops_gets_one_paused_row() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("Merlot", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("merlot", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
            ],
        );
        assert_eq!(
            paused_keywords(&new, &base),
            [("merlot".to_string(), "Phrase".to_string())]
        );
    }

    #[test]
    fn dropped_items_names_broad_as_the_match_type_to_pause() {
        let (new, mut base) = kept_group_setup();
        with_keyword_report(
            &mut base,
            "tintos",
            vec![kperf(
                "rioja",
                ReportedMatch::Broad,
                Some(LiveStatus::Enabled),
            )],
        );
        let found: Vec<(&str, ReportedMatch)> = dropped_items(&base, &Guardrails::default(), &new)
            .into_iter()
            .filter_map(|d| match d {
                Dropped::Keyword {
                    text, match_type, ..
                } => Some((text, match_type)),
                _ => None,
            })
            .collect();
        assert_eq!(found, [("rioja", ReportedMatch::Broad)]);
    }

    fn keyword_rows(account: &Account) -> Vec<BTreeMap<String, String>> {
        let file = export_editor(&crate::testutil::input(), account).unwrap();
        read_editor(&file.bytes)
            .unwrap()
            .into_iter()
            .filter(|r| r.get("Keyword").is_some_and(|k| !k.is_empty()))
            .collect()
    }

    fn cell(r: &BTreeMap<String, String>, k: &str) -> String {
        r.get(k).cloned().unwrap_or_default()
    }

    #[test]
    fn campaign_negatives_are_written_once_with_empty_ad_group() {
        let mut c = search(
            "Catalogo",
            &[("tintos", &["malbec"]), ("brancos", &["riesling"])],
        );
        c.negatives = vec![
            keyword("free", MatchType::Phrase),
            keyword("jobs", MatchType::Exact),
        ];
        c.ad_groups[0].negatives = vec![keyword("recipe", MatchType::Phrase)];
        let account = Account {
            brand_kit: None,
            campaigns: vec![c],
        };
        let rows = keyword_rows(&account);
        let kinds = |text: &str| {
            rows.iter()
                .filter(|r| cell(r, "Keyword") == text)
                .map(|r| {
                    (
                        cell(r, "Ad Group"),
                        cell(r, "Criterion Type"),
                        cell(r, "Status"),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds("free"),
            [(
                "".into(),
                "Campaign Negative Phrase".into(),
                "Enabled".into()
            )],
            "a campaign phrase negative is written once, Ad Group empty"
        );
        assert_eq!(
            kinds("jobs"),
            [(
                "".into(),
                "Campaign Negative Exact".into(),
                "Enabled".into()
            )],
        );
        assert_eq!(
            kinds("recipe"),
            [("tintos".into(), "Negative Phrase".into(), "Enabled".into())],
            "an ad-group negative stays on that group"
        );
        assert!(
            kinds("malbec").iter().all(|(_, kind, _)| kind == "Phrase"),
            "positives stay Phrase, never a negative label"
        );
        assert!(
            rows.iter().all(|r| {
                let kind = cell(r, "Criterion Type");
                !(cell(r, "Keyword") == "free" && kind == "Negative Phrase")
                    && !(cell(r, "Keyword") == "free" && kind == "Phrase")
                    && !(cell(r, "Keyword") == "jobs" && kind == "Negative Exact")
                    && !(cell(r, "Keyword") == "jobs" && kind == "Exact")
            }),
            "campaign negatives must not be cloned onto ad groups as Negative Phrase or as positives"
        );
    }

    #[test]
    fn a_duplicate_ad_group_negative_is_not_written_when_it_is_already_a_campaign_negative() {
        let mut c = search("Catalogo", &[("tintos", &["malbec"])]);
        c.negatives = vec![keyword("free", MatchType::Phrase)];
        c.ad_groups[0].negatives = vec![keyword("free", MatchType::Phrase)];
        let account = Account {
            brand_kit: None,
            campaigns: vec![c],
        };
        let rows = keyword_rows(&account);
        let free: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Keyword") == "free")
            .map(|r| (cell(r, "Ad Group"), cell(r, "Criterion Type")))
            .collect();
        assert_eq!(free, [("".into(), "Campaign Negative Phrase".into())]);
    }

    #[test]
    fn an_enabled_positive_that_is_only_a_negative_in_the_plan_is_paused() {
        let mut new = search("Catalogo", &[("tintos", &["malbec"])]);
        new.negatives = vec![keyword("buy", MatchType::Phrase)];
        let account = Account {
            brand_kit: None,
            campaigns: vec![new],
        };
        let mut base = live(
            vec![search("Catalogo", &[("tintos", &["malbec"])])],
            &[("Catalogo", LiveStatus::Enabled)],
        );
        with_keyword_report(
            &mut base,
            "tintos",
            vec![
                kperf("malbec", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("buy", ReportedMatch::Phrase, Some(LiveStatus::Enabled)),
                kperf("buy", ReportedMatch::Exact, Some(LiveStatus::Enabled)),
                kperf("jobs", ReportedMatch::Broad, Some(LiveStatus::Enabled)),
            ],
        );
        let paused = paused_keywords(&account, &base);
        assert_eq!(
            paused,
            [
                ("buy".to_string(), "Exact".to_string()),
                ("buy".to_string(), "Phrase".to_string()),
                ("jobs".to_string(), "Broad".to_string()),
            ],
            "a leftover Enabled positive is paused even when the plan holds the same text as a negative"
        );
        let file = export_editor_live(&crate::testutil::input(), &account, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        let buy_neg: Vec<_> = rows
            .iter()
            .filter(|r| {
                r.get("Keyword").map(String::as_str) == Some("buy")
                    && r.get("Criterion Type").map(String::as_str)
                        == Some("Campaign Negative Phrase")
            })
            .map(|r| {
                (
                    r.get("Ad Group").cloned().unwrap_or_default(),
                    r.get("Status").cloned().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            buy_neg,
            [("".into(), "Enabled".into())],
            "the campaign negative stays enabled next to the paused leftover positives"
        );
    }

    fn kit() -> BrandKit {
        BrandKit {
            differentiators: vec![],
            headlines: vec!["Kit headline".into()],
            descriptions: vec!["Kit description".into()],
        }
    }

    fn texts(v: &[&str]) -> Vec<String> {
        v.iter().map(|t| (*t).to_string()).collect()
    }

    /// A Search campaign whose only group "tintos" carries `headlines` and one description.
    fn with_ad(headlines: &[&str], pins: &[(&str, u8)]) -> Campaign {
        let mut c = search("Catalogo", &[("tintos", &["malbec"])]);
        c.ad_groups[0].rsa = Rsa {
            headlines: texts(headlines),
            descriptions: texts(&["Desc um"]),
            path1: Some("vinhos".into()),
            headline_pins: pins
                .iter()
                .map(|(t, p)| Pin {
                    text: (*t).into(),
                    position: *p,
                })
                .collect(),
            ..Default::default()
        };
        c
    }

    fn account_with(c: Campaign) -> Account {
        Account {
            brand_kit: Some(kit()),
            campaigns: vec![c],
        }
    }

    fn live_of(c: Campaign) -> Live {
        let mut base = live(vec![c], &[("Catalogo", LiveStatus::Enabled)]);
        base.baseline.brand_kit = Some(kit());
        base
    }

    /// Texts of the old ad that Google rated Low after they ran, in the group "tintos".
    fn with_low_texts(base: &mut Live, texts: &[&str]) {
        let assets = texts
            .iter()
            .map(|t| crate::perf::AssetPerf {
                text: (*t).into(),
                kind: "Headline".into(),
                label: crate::perf::AssetLabel::Low,
                label_text: String::new(),
                impressions: 500,
                clicks: 0,
                cost: Cents(0),
                conversions: 0.0,
                ctr_pct: None,
                pinned: None,
                status: None,
            })
            .collect();
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            assets,
            ..Default::default()
        }];
    }

    fn header_of(file: &CsvFile) -> Vec<String> {
        let units: Vec<u16> = file.bytes[2..]
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let text = String::from_utf16(&units).unwrap();
        text.lines()
            .next()
            .unwrap()
            .split('\t')
            .map(String::from)
            .collect()
    }

    fn ad_rows(account: &Account, base: &Live) -> Vec<BTreeMap<String, String>> {
        ad_rows_with(&crate::testutil::input(), account, base)
    }

    fn ad_rows_with(
        input: &Input,
        account: &Account,
        base: &Live,
    ) -> Vec<BTreeMap<String, String>> {
        // Both files: the pause of a replaced App or Demand Gen ad is in the second one.
        let files = [
            export_editor_live(input, account, Some(base)),
            export_editor_pauses(input, account, Some(base)),
        ];
        files
            .into_iter()
            .flatten()
            .flat_map(|f| read_editor(&f.bytes).unwrap())
            .filter(|r| r.contains_key("Ad type"))
            .collect()
    }

    #[test]
    fn a_run_without_pins_has_no_position_columns() {
        let account = account_with(with_ad(&["A", "B", "C"], &[]));
        let file = export_editor(&crate::testutil::input(), &account).unwrap();
        assert!(header_of(&file).iter().all(|c| !c.contains("position")));
    }

    #[test]
    fn a_pinned_headline_writes_its_position_in_the_ad_row() {
        let account = account_with(with_ad(&["A", "Winner", "C"], &[("winner", 1)]));
        let file = export_editor(&crate::testutil::input(), &account).unwrap();
        let header = header_of(&file);
        assert!(header.contains(&"Headline 2 position".to_string()));
        assert!(header.contains(&"Description 1 position".to_string()));
        let ad = read_editor(&file.bytes)
            .unwrap()
            .into_iter()
            .find(|r| r.contains_key("Ad type"))
            .unwrap();
        assert_eq!(cell(&ad, "Headline 2"), "Winner");
        assert_eq!(cell(&ad, "Headline 2 position"), "1");
        assert_eq!(cell(&ad, "Headline 1 position"), "");
    }

    #[test]
    fn a_replaced_rsa_with_no_low_texts_runs_as_a_test_and_pauses_nothing() {
        let old = with_ad(&["Velho um", "Velho dois"], &[]);
        let new = with_ad(&["Novo um", "Novo dois"], &[]);
        let rows = ad_rows(&account_with(new), &live_of(old));
        assert_eq!(rows.len(), 1, "one RSA row, the new ad: {rows:?}");
        assert_eq!(cell(&rows[0], "Status"), "Enabled");
        assert_eq!(cell(&rows[0], "Headline 1"), "Novo um");
    }

    /// The Demand Gen campaign "Feed" with its group "tintos" on `url`.
    fn feed_on(url: &str) -> Campaign {
        let mut c = demand_gen();
        c.asset_groups[0].final_url = url.into();
        c
    }

    fn feed_live(c: Campaign) -> Live {
        live(vec![c], &[("Feed", LiveStatus::Enabled)])
    }

    #[test]
    fn a_demand_gen_group_moved_to_another_page_writes_the_new_ad_and_pauses_the_old_one() {
        let base = feed_live(feed_on("https://vinellu.com/"));
        let account = Account {
            brand_kit: None,
            campaigns: vec![feed_on("https://vinellu.com/app")],
        };
        let rows = ad_rows(&account, &base);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let with = |status: &str| {
            rows.iter()
                .find(|r| cell(r, "Status") == status)
                .unwrap_or_else(|| panic!("no {status} ad in {rows:?}"))
        };
        let (new, old) = (with("Enabled"), with("Paused"));
        assert_eq!(cell(new, "Final URL"), "https://vinellu.com/app");
        assert_eq!(cell(old, "Final URL"), "https://vinellu.com/");
        for ad in [new, old] {
            assert_eq!(cell(ad, "Ad type"), "Demand Gen image ad");
            assert_eq!(cell(ad, "Campaign"), "Feed");
            assert_eq!(cell(ad, "Ad Group"), "tintos");
            assert_eq!(cell(ad, "Headline 1"), "H");
            assert_eq!(cell(ad, "Description 1"), "D");
        }
    }

    /// A live ad of the group "tintos" of "Feed" as the Ads report lists it.
    fn live_ad(id: &str, ad_type: &str, url: &str, status: LiveStatus) -> crate::perf::AdPerf {
        let text = |t: &str| AdText {
            text: t.into(),
            pin: None,
        };
        crate::perf::AdPerf {
            id: id.into(),
            status: Some(status),
            ad_type: ad_type.into(),
            final_url: url.into(),
            headlines: vec![text(&format!("Comunidade H{id}"))],
            descriptions: vec![text(&format!("Comunidade D{id}"))],
            ..Default::default()
        }
    }

    fn set_live_ads(base: &mut Live, ads: Vec<crate::perf::AdPerf>) {
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            ads,
            ..Default::default()
        }];
    }

    /// The baseline on the home page, two enabled live ads on /comunidade, one image and one video.
    fn comunidade_base() -> Live {
        let mut base = feed_live(feed_on("https://vinellu.com"));
        let on = "https://vinellu.com/comunidade";
        set_live_ads(
            &mut base,
            vec![
                live_ad("1001", "Demand Gen image ad", on, LiveStatus::Enabled),
                live_ad("1002", "Demand Gen video ad", on, LiveStatus::Enabled),
            ],
        );
        base
    }

    fn feed_account(url: &str) -> Account {
        Account {
            brand_kit: None,
            campaigns: vec![feed_on(url)],
        }
    }

    fn paused_of(rows: &[BTreeMap<String, String>]) -> Vec<&BTreeMap<String, String>> {
        rows.iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .collect()
    }

    fn assert_pauses_the_live_ads(rows: &[BTreeMap<String, String>]) {
        let paused = paused_of(rows);
        assert_eq!(
            paused.len(),
            1,
            "only the live image ad is paused: {rows:?}"
        );
        let row = paused[0];
        assert_eq!(cell(row, "Ad type"), "Demand Gen image ad");
        assert_eq!(cell(row, "Final URL"), "https://vinellu.com/comunidade");
        assert_eq!(cell(row, "Headline 1"), "Comunidade H1001");
        assert_eq!(cell(row, "Description 1"), "Comunidade D1001");
        assert!(!row.contains_key("Ad ID"), "{row:?}");
        assert!(
            rows.iter()
                .all(|r| cell(r, "Ad type") != "Demand Gen video ad"),
            "{rows:?}"
        );
    }

    #[test]
    fn a_demand_gen_rewrite_pauses_only_the_live_image_ad() {
        let base = comunidade_base();
        let new = feed_account("https://vinellu.com/ofertas");
        let rows = ad_rows(&new, &base);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_pauses_the_live_ads(&rows);
        let enabled = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Enabled")
            .count();
        assert_eq!(enabled, 1, "{rows:?}");
        let ids = |ads: &[&AdPerf]| ads.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
        let items = dropped_items(&base, &Guardrails::default(), &new);
        let asset: Vec<_> = items
            .iter()
            .filter_map(|d| match d {
                Dropped::AssetAd { live, kept, .. } => Some((ids(live), ids(kept))),
                _ => None,
            })
            .collect();
        assert_eq!(
            asset,
            vec![(vec!["1001".to_string()], vec!["1002".to_string()])]
        );
    }

    #[test]
    fn a_demand_gen_rewrite_with_only_a_video_or_carousel_ad_live_pauses_nothing() {
        for ad_type in ["Demand Gen video ad", "Demand Gen carousel ad"] {
            let mut base = feed_live(feed_on("https://vinellu.com"));
            let on = "https://vinellu.com/comunidade";
            set_live_ads(
                &mut base,
                vec![live_ad("1002", ad_type, on, LiveStatus::Enabled)],
            );
            let new = feed_account("https://vinellu.com/ofertas");
            let rows = ad_rows(&new, &base);
            assert!(paused_of(&rows).is_empty(), "{ad_type}: {rows:?}");
            assert_eq!(rows.len(), 1, "{ad_type}: {rows:?}");
            assert_eq!(cell(&rows[0], "Status"), "Enabled");
            assert_eq!(cell(&rows[0], "Ad type"), "Demand Gen image ad");
            let items = dropped_items(&base, &Guardrails::default(), &new);
            let asset: Vec<_> = items
                .iter()
                .filter_map(|d| match d {
                    Dropped::AssetAd { live, kept, .. } => Some((
                        live.len(),
                        kept.iter().map(|a| a.id.clone()).collect::<Vec<_>>(),
                    )),
                    _ => None,
                })
                .collect();
            assert_eq!(asset, vec![(0, vec!["1002".to_string()])], "{ad_type}");
            let mut md = String::new();
            crate::report_live::changes(&mut md, &base, &new, false, &Guardrails::default());
            let stays = format!(
                "the live {ad_type} on {on} (ad id 1002) stays on, because the Editor file cannot write that ad type"
            );
            assert!(md.contains(&stays), "{ad_type}: {md}");
            assert!(!md.contains("is paused by the import"), "{ad_type}: {md}");
            assert!(
                !md.contains("names the ad of the last run"),
                "{ad_type}: {md}"
            );
        }
    }

    #[test]
    fn a_demand_gen_pause_names_the_live_ads_not_the_last_run() {
        let base = comunidade_base();
        for url in [
            "https://vinellu.com/comunidade",
            "https://vinellu.com/ofertas",
        ] {
            let rows = ad_rows(&feed_account(url), &base);
            assert_eq!(rows.len(), 2, "{rows:?}");
            assert_pauses_the_live_ads(&rows);
            let new = rows
                .iter()
                .find(|r| cell(r, "Status") == "Enabled")
                .unwrap();
            assert_eq!(cell(new, "Final URL"), url);
        }
    }

    #[test]
    fn a_demand_gen_ad_on_another_page_is_not_paused_when_the_plan_did_not_rewrite_it() {
        let base = comunidade_base();
        let account = feed_account("https://vinellu.com");
        let rows = ad_rows(&account, &base);
        assert!(paused_of(&rows).is_empty(), "{rows:?}");
        let planned = &account.campaigns[0].asset_groups[0];
        let enabled: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Enabled")
            .filter(|r| cell(r, "Campaign") == "Feed" && cell(r, "Ad Group") == "tintos")
            .collect();
        assert_eq!(enabled.len(), 1, "{rows:?}");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(cell(enabled[0], "Final URL"), planned.final_url);
        assert_eq!(cell(enabled[0], "Ad type"), "Demand Gen image ad");
        for (i, h) in planned.headlines.iter().enumerate() {
            assert_eq!(cell(enabled[0], &format!("Headline {}", i + 1)), *h);
        }
        for (i, d) in planned.descriptions.iter().enumerate() {
            assert_eq!(cell(enabled[0], &format!("Description {}", i + 1)), *d);
        }
    }

    #[test]
    fn a_rewrite_on_the_forced_exported_page_pauses_the_live_image_ad_of_another_page() {
        let exported = "https://example.com/app";
        let live_page = "https://example.com/news";
        let mut base = feed_live(feed_on(exported));
        set_live_ads(
            &mut base,
            vec![
                live_ad(
                    "1001",
                    "Demand Gen image ad",
                    live_page,
                    LiveStatus::Enabled,
                ),
                live_ad(
                    "1002",
                    "Demand Gen video ad",
                    live_page,
                    LiveStatus::Enabled,
                ),
            ],
        );
        let mut account = feed_account(exported);
        let unchanged = ad_rows(&account, &base);
        assert!(paused_of(&unchanged).is_empty(), "{unchanged:?}");

        account.campaigns[0].asset_groups[0].headlines = vec!["Rewritten".into()];
        let rows = ad_rows(&account, &base);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let paused = paused_of(&rows);
        assert_eq!(paused.len(), 1, "{rows:?}");
        assert_eq!(cell(paused[0], "Ad type"), "Demand Gen image ad");
        assert_eq!(cell(paused[0], "Final URL"), live_page);
        assert!(
            paused
                .iter()
                .all(|r| cell(r, "Ad type") != "Demand Gen video ad"),
            "{rows:?}"
        );
        let new = rows
            .iter()
            .find(|r| cell(r, "Status") == "Enabled")
            .unwrap();
        assert_eq!(cell(new, "Final URL"), exported);
        assert_eq!(cell(new, "Headline 1"), "Rewritten");
    }

    #[test]
    fn a_live_asset_ad_with_the_same_texts_in_another_order_is_the_new_ad() {
        let url = "https://vinellu.com/app";
        let mut g = demand_gen().asset_groups.remove(0);
        g.final_url = url.into();
        g.headlines = vec!["A".into(), "B".into()];
        g.descriptions = vec!["C".into(), "D".into()];
        let ad = |url: &str, h: [&str; 2], d: [&str; 2]| {
            let text = |t: &&str| AdText {
                text: (*t).into(),
                pin: None,
            };
            crate::perf::AdPerf {
                final_url: url.into(),
                headlines: h.iter().map(text).collect(),
                descriptions: d.iter().map(text).collect(),
                ..Default::default()
            }
        };
        assert!(is_new_asset_ad(&ad(url, ["B", "A"], ["D", "C"]), &g));
        assert!(!is_new_asset_ad(&ad(url, ["A", "A"], ["C", "D"]), &g));
        let other = "https://vinellu.com/ofertas";
        assert!(!is_new_asset_ad(&ad(other, ["B", "A"], ["D", "C"]), &g));
    }

    #[test]
    fn a_demand_gen_pause_with_no_live_ad_in_the_reports_falls_back_to_the_last_run() {
        let base = feed_live(feed_on("https://vinellu.com/"));
        let new = feed_account("https://vinellu.com/app");
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert!(
            items
                .iter()
                .any(|d| matches!(d, Dropped::AssetAd { live, .. } if live.is_empty())),
            "{items:?}"
        );
        let rows = ad_rows(&new, &base);
        let paused = paused_of(&rows);
        assert_eq!(paused.len(), 1, "{rows:?}");
        assert_eq!(cell(paused[0], "Final URL"), "https://vinellu.com/");
    }

    #[test]
    fn a_paused_removed_or_new_live_ad_gets_no_pause_row() {
        let mut base = feed_live(feed_on("https://vinellu.com"));
        let on = "https://vinellu.com/comunidade";
        let mut same_as_new = live_ad("1003", "Demand Gen image ad", on, LiveStatus::Enabled);
        same_as_new.headlines[0].text = "H".into();
        same_as_new.descriptions[0].text = "D".into();
        set_live_ads(
            &mut base,
            vec![
                live_ad("1001", "Demand Gen image ad", on, LiveStatus::Paused),
                live_ad("1002", "Demand Gen video ad", on, LiveStatus::Removed),
                same_as_new,
            ],
        );
        let rows = ad_rows(&feed_account(on), &base);
        assert!(paused_of(&rows).is_empty(), "{rows:?}");
    }

    #[test]
    fn an_app_pause_names_the_live_app_ad() {
        let mut base = app_base(&["Velho"]);
        set_live_ads_of(
            &mut base,
            "Catalogo",
            vec![live_ad("1001", "App ad", "", LiveStatus::Enabled)],
        );
        let rows = ad_rows(&app_account(&["Novo"]), &base);
        let paused = paused_of(&rows);
        assert_eq!(paused.len(), 1, "{rows:?}");
        assert_eq!(cell(paused[0], "Ad type"), "App ad for installs");
        assert_eq!(cell(paused[0], "Headline 1"), "Comunidade H1001");
        assert_eq!(cell(paused[0], "Final URL"), "");
    }

    fn set_live_ads_of(base: &mut Live, campaign: &str, ads: Vec<crate::perf::AdPerf>) {
        let p = base
            .performance
            .campaigns
            .iter_mut()
            .find(|c| c.name == campaign)
            .unwrap();
        p.ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            ads,
            ..Default::default()
        }];
    }

    #[test]
    fn a_demand_gen_group_kept_on_its_page_pauses_no_ad() {
        let base = feed_live(feed_on("https://vinellu.com/app"));
        let account = Account {
            brand_kit: None,
            campaigns: vec![feed_on("https://vinellu.com/app")],
        };
        let rows = ad_rows(&account, &base);
        assert!(
            rows.iter().all(|r| cell(r, "Status") != "Paused"),
            "{rows:?}"
        );
    }

    #[test]
    fn a_search_group_moved_to_another_page_runs_the_new_ad_as_a_test() {
        let mut old = with_ad(&["Velho um", "Velho dois"], &[]);
        old.ad_groups[0].final_url = "https://vinellu.com/".into();
        let mut new = old.clone();
        new.ad_groups[0].final_url = "https://vinellu.com/app".into();
        let rows = ad_rows(&account_with(new), &live_of(old));
        assert_eq!(rows.len(), 1, "the new ad only, nothing paused: {rows:?}");
        assert_eq!(cell(&rows[0], "Status"), "Enabled");
        assert_eq!(cell(&rows[0], "Final URL"), "https://vinellu.com/app");
    }

    #[test]
    fn a_replaced_rsa_whose_low_text_ran_pauses_the_old_ad_by_its_content() {
        let old = with_ad(&["Velho um", "Velho dois"], &[]);
        let new = with_ad(&["Novo um", "Novo dois"], &[]);
        let mut base = live_of(old);
        with_low_texts(&mut base, &["Velho um"]);
        let rows = ad_rows(&account_with(new), &base);
        let paused: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .collect();
        assert_eq!(paused.len(), 1, "{rows:?}");
        let p = paused[0];
        assert_eq!(cell(p, "Ad type"), "Responsive search ad");
        assert_eq!(cell(p, "Campaign"), "Catalogo");
        assert_eq!(cell(p, "Ad Group"), "tintos");
        assert_eq!(cell(p, "Headline 1"), "Velho um");
        assert_eq!(cell(p, "Headline 3"), "Kit headline");
        assert_eq!(cell(p, "Description 1"), "Desc um");
        assert_eq!(cell(p, "Final URL"), "https://vinellu.com/app");
        let enabled: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Enabled")
            .collect();
        assert_eq!(enabled.len(), 1);
        assert_eq!(cell(enabled[0], "Headline 1"), "Novo um");
    }

    #[test]
    fn a_low_text_of_another_ad_or_a_thin_campaign_does_not_pause_the_old_ad() {
        let old = with_ad(&["Velho um", "Velho dois"], &[]);
        let new = with_ad(&["Novo um", "Novo dois"], &[]);
        let mut base = live_of(old.clone());
        with_low_texts(&mut base, &["Texto de outro anuncio"]);
        let rows = ad_rows(&account_with(new.clone()), &base);
        assert!(
            rows.iter().all(|r| cell(r, "Status") == "Enabled"),
            "{rows:?}"
        );
        let mut thin = live_of(old);
        with_low_texts(&mut thin, &["Velho um"]);
        thin.performance.campaigns[0].thin = true;
        let rows = ad_rows(&account_with(new), &thin);
        assert!(
            rows.iter().all(|r| cell(r, "Status") == "Enabled"),
            "{rows:?}"
        );
    }

    #[test]
    fn an_rsa_that_did_not_change_is_not_paused() {
        let same = with_ad(&["Igual um", "Igual dois"], &[]);
        let rows = ad_rows(&account_with(same.clone()), &live_of(same));
        assert!(
            rows.iter().all(|r| cell(r, "Status") == "Enabled"),
            "{rows:?}"
        );
    }

    #[test]
    fn a_pin_alone_makes_a_new_ad_and_pauses_the_old_one_when_a_low_text_ran() {
        let old = with_ad(&["Um", "Winner"], &[]);
        let new = with_ad(&["Um", "Winner"], &[("Winner", 1)]);
        let mut base = live_of(old);
        with_low_texts(&mut base, &["Um"]);
        let rows = ad_rows(&account_with(new), &base);
        let paused: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .collect();
        assert_eq!(paused.len(), 1, "{rows:?}");
        assert_eq!(
            cell(paused[0], "Headline 2 position"),
            "",
            "the old ad had no pin"
        );
    }

    #[test]
    fn the_old_ad_keeps_its_own_pins_in_the_paused_row() {
        let old = with_ad(&["Um", "Winner"], &[("Winner", 2)]);
        let new = with_ad(&["Outro", "Winner"], &[]);
        let mut base = live_of(old);
        with_low_texts(&mut base, &["Um"]);
        let rows = ad_rows(&account_with(new), &base);
        let p = rows.iter().find(|r| cell(r, "Status") == "Paused").unwrap();
        assert_eq!(cell(p, "Headline 2 position"), "2");
    }

    #[test]
    fn a_baseline_without_an_ad_has_nothing_to_pause() {
        let old = search("Catalogo", &[("tintos", &["malbec"])]);
        let new = with_ad(&["Novo um"], &[]);
        let mut base = live(vec![old], &[("Catalogo", LiveStatus::Enabled)]);
        base.baseline.brand_kit = None;
        let rows = ad_rows(&account_with(new), &base);
        assert!(
            rows.iter().all(|r| cell(r, "Status") == "Enabled"),
            "{rows:?}"
        );
    }

    #[test]
    fn dropped_items_names_the_replaced_ad_as_a_test_or_as_a_pause() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let count = |base: &Live, f: fn(&Dropped) -> bool| {
            dropped_items(base, &Guardrails::default(), &new)
                .into_iter()
                .filter(|d| f(d))
                .count()
        };
        let is_ad = |d: &Dropped| matches!(d, Dropped::Ad { .. });
        let is_test = |d: &Dropped| matches!(d, Dropped::AdTest { .. });
        assert_eq!((count(&base, is_ad), count(&base, is_test)), (0, 1));
        with_low_texts(&mut base, &["Velho"]);
        assert_eq!((count(&base, is_ad), count(&base, is_test)), (1, 0));
    }

    /// A report ad whose texts and page are the ones the baseline exported for "tintos", or `own`.
    fn report_ad(
        base: &Live,
        id: &str,
        own: Option<&[&str]>,
        status: LiveStatus,
        (impressions, clicks): (u64, u64),
    ) -> crate::perf::AdPerf {
        let exported = merged_or_plain(
            &base.baseline.campaigns[0].ad_groups[0].rsa,
            base.baseline.brand_kit.as_ref(),
        );
        let text = |t: &String| crate::perf::AdText {
            text: t.clone(),
            pin: None,
        };
        let headlines: Vec<String> = match own {
            Some(h) => h.iter().map(|t| (*t).to_string()).collect(),
            None => exported.headlines.clone(),
        };
        let mut ad = crate::perf::AdPerf {
            id: id.into(),
            status: Some(status),
            final_url: base.baseline.campaigns[0].ad_groups[0].final_url.clone(),
            headlines: headlines.iter().map(text).collect(),
            descriptions: exported.descriptions.iter().map(text).collect(),
            ..Default::default()
        };
        ad.metrics.impressions = impressions;
        ad.metrics.clicks = clicks;
        ad
    }

    /// The ads the report lists in the group "tintos".
    fn put_ads(base: &mut Live, ads: Vec<crate::perf::AdPerf>) {
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            ads,
            ..Default::default()
        }];
    }

    /// Low texts in the group "tintos", keeping the ads `put_ads` set.
    fn with_low_assets(base: &mut Live, texts: &[&str]) {
        let ads = std::mem::take(&mut base.performance.campaigns[0].ad_groups[0].ads);
        with_low_texts(base, texts);
        base.performance.campaigns[0].ad_groups[0].ads = ads;
    }

    fn status_count(rows: &[BTreeMap<String, String>], status: &str) -> usize {
        rows.iter().filter(|r| cell(r, "Status") == status).count()
    }

    #[test]
    fn a_rewrite_with_no_finding_in_a_group_serving_three_ads_adds_and_pauses_nothing() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 10)),
            report_ad(
                &base,
                "2",
                Some(&["Dois"]),
                LiveStatus::Enabled,
                (1_000, 10),
            ),
            report_ad(
                &base,
                "3",
                Some(&["Tres"]),
                LiveStatus::Enabled,
                (1_000, 10),
            ),
        ];
        put_ads(&mut base, ads);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        let held = items
            .iter()
            .filter(|d| matches!(d, Dropped::AdHeld { full: true, .. }))
            .count();
        assert_eq!(held, 1, "{items:?}");
        assert!(
            items.iter().all(|d| !matches!(
                d,
                Dropped::Ad { .. } | Dropped::LiveAd { .. } | Dropped::AdTest { .. }
            )),
            "{items:?}"
        );
        let rows = ad_rows(&new, &base);
        assert!(rows.is_empty(), "no ad row, new or paused: {rows:?}");
    }

    #[test]
    fn a_group_serving_two_ads_runs_the_rewrite_as_a_test_and_pauses_nothing() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 10)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (1_000, 10),
            ),
        ];
        put_ads(&mut base, ads);
        let is_test = |d: &Dropped| matches!(d, Dropped::AdTest { .. });
        assert_eq!(
            dropped_items(&base, &Guardrails::default(), &new)
                .iter()
                .filter(|d| is_test(d))
                .count(),
            1
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(
            (
                status_count(&rows, "Enabled"),
                status_count(&rows, "Paused")
            ),
            (1, 0),
            "{rows:?}"
        );
    }

    fn only_on_findings() -> Input {
        let mut input = crate::testutil::input();
        input.guardrails.rewrite_only_on_findings = true;
        input
    }

    /// A group serving two ads, with room for the rewrite, and the rewrite.
    fn a_group_with_room() -> (Account, Live) {
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(with_ad(&["Velho"], &[]));
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 10)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (1_000, 10),
            ),
        ];
        put_ads(&mut base, ads);
        (new, base)
    }

    #[test]
    fn a_group_with_room_and_no_finding_tests_the_rewrite_unless_rewrite_only_on_findings() {
        let (new, base) = a_group_with_room();
        let off = dropped_items(&base, &Guardrails::default(), &new);
        assert!(
            matches!(off.as_slice(), [Dropped::AdTest { .. }]),
            "{off:?}"
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Enabled"), 1, "{rows:?}");

        let guard = only_on_findings().guardrails;
        let on = dropped_items(&base, &guard, &new);
        assert!(
            matches!(on.as_slice(), [Dropped::AdHeld { full: false, .. }]),
            "{on:?}"
        );
        assert_eq!(
            held_ads(&base, &guard, &new),
            vec![(normalize("Catalogo"), normalize("tintos"))]
        );
        let rows = ad_rows_with(&only_on_findings(), &new, &base);
        assert!(rows.is_empty(), "no new ad row and no pause: {rows:?}");
    }

    #[test]
    fn rewrite_only_on_findings_holds_a_group_that_has_no_ads_report() {
        let new = account_with(with_ad(&["Novo"], &[]));
        let base = live_of(with_ad(&["Velho"], &[]));
        let off = dropped_items(&base, &Guardrails::default(), &new);
        assert!(
            matches!(off.as_slice(), [Dropped::AdTest { .. }]),
            "{off:?}"
        );
        let guard = only_on_findings().guardrails;
        let on = dropped_items(&base, &guard, &new);
        assert!(
            matches!(on.as_slice(), [Dropped::AdHeld { full: false, .. }]),
            "{on:?}"
        );
    }

    #[test]
    fn rewrite_only_on_findings_holds_a_rewrite_when_the_old_ad_is_paused_in_the_report() {
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(with_ad(&["Velho"], &[]));
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Paused, (1_000, 10)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (1_000, 10),
            ),
        ];
        put_ads(&mut base, ads);
        let off = dropped_items(&base, &Guardrails::default(), &new);
        assert!(off.is_empty(), "{off:?}");
        let guard = only_on_findings().guardrails;
        let on = dropped_items(&base, &guard, &new);
        assert!(
            matches!(on.as_slice(), [Dropped::AdHeld { full: false, .. }]),
            "{on:?}"
        );
    }

    #[test]
    fn a_low_assets_finding_still_swaps_the_ad_under_rewrite_only_on_findings() {
        let (new, mut base) = a_group_with_room();
        with_low_assets(&mut base, &["Velho"]);
        let guard = only_on_findings().guardrails;
        let items = dropped_items(&base, &guard, &new);
        assert!(
            items.iter().any(|d| matches!(d, Dropped::Ad { .. })),
            "{items:?}"
        );
        assert!(
            items.iter().all(|d| !matches!(d, Dropped::AdHeld { .. })),
            "{items:?}"
        );
        let rows = ad_rows_with(&only_on_findings(), &new, &base);
        assert_eq!(
            (
                status_count(&rows, "Enabled"),
                status_count(&rows, "Paused")
            ),
            (1, 1),
            "{rows:?}"
        );
    }

    #[test]
    fn a_trailing_ad_still_swaps_the_ad_under_rewrite_only_on_findings() {
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(with_ad(&["Velho"], &[]));
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (2_500, 100)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (1_000, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let guard = only_on_findings().guardrails;
        let items = dropped_items(&base, &guard, &new);
        assert!(
            items.iter().any(|d| matches!(d, Dropped::Ad { .. })),
            "{items:?}"
        );
        assert!(
            items.iter().all(|d| !matches!(d, Dropped::AdHeld { .. })),
            "{items:?}"
        );
    }

    #[test]
    fn a_group_serving_three_ads_never_gets_a_fourth_enabled() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = three_ads(&base);
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Enabled"), 0, "{rows:?}");
        assert_eq!(status_count(&rows, "Paused"), 0, "{rows:?}");
    }

    /// The exported ad and two others, all enabled with the same rates.
    fn three_ads(base: &Live) -> Vec<crate::perf::AdPerf> {
        vec![
            report_ad(base, "1", None, LiveStatus::Enabled, (1_000, 10)),
            report_ad(base, "2", Some(&["Dois"]), LiveStatus::Enabled, (1_000, 10)),
            report_ad(base, "3", Some(&["Tres"]), LiveStatus::Enabled, (1_000, 10)),
        ]
    }

    #[test]
    fn a_low_text_that_ran_still_pauses_the_old_ad_in_a_group_serving_three() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = three_ads(&base);
        put_ads(&mut base, ads);
        with_low_assets(&mut base, &["Velho"]);
        let rows = ad_rows(&new, &base);
        let paused: Vec<String> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .map(|r| cell(r, "Headline 1"))
            .collect();
        assert_eq!(paused, vec!["Velho".to_string()], "{rows:?}");
        let enabled = rows
            .iter()
            .find(|r| cell(r, "Status") == "Enabled")
            .unwrap();
        assert_eq!(cell(enabled, "Headline 1"), "Novo");
    }

    #[test]
    fn a_trailing_ad_in_a_group_serving_three_is_paused_and_the_rewrite_runs_as_a_test() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 100)),
            report_ad(
                &base,
                "2",
                Some(&["Dois"]),
                LiveStatus::Enabled,
                (1_000, 100),
            ),
            report_ad(
                &base,
                "3",
                Some(&["Tres"]),
                LiveStatus::Enabled,
                (2_500, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        let paused: Vec<String> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .map(|r| cell(r, "Headline 1"))
            .collect();
        assert_eq!(paused, vec!["Tres".to_string()], "{rows:?}");
        let enabled = rows
            .iter()
            .find(|r| cell(r, "Status") == "Enabled")
            .unwrap();
        assert_eq!(cell(enabled, "Headline 1"), "Novo");
    }

    #[test]
    fn a_trailing_live_ad_that_is_not_the_exported_one_is_paused_and_nothing_is_added() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(old.clone());
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 100)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (2_500, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Enabled"), 1, "{rows:?}");
        let paused: Vec<String> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .map(|r| cell(r, "Headline 1"))
            .collect();
        assert_eq!(paused, vec!["Outro".to_string()], "{rows:?}");
        let enabled = rows
            .iter()
            .find(|r| cell(r, "Status") == "Enabled")
            .unwrap();
        assert_eq!(cell(enabled, "Headline 1"), "Velho");
    }

    #[test]
    fn a_trailing_exported_ad_is_not_paused_by_the_finding() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(old.clone());
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (2_500, 100)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (1_000, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Paused"), 0, "{rows:?}");
    }

    /// The rows of the paused ads, as (headline, url, headline position).
    fn paused_ads(rows: &[BTreeMap<String, String>]) -> Vec<(String, String, String)> {
        rows.iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .map(|r| {
                (
                    cell(r, "Headline 1"),
                    cell(r, "Final URL"),
                    cell(r, "Headline 1 position"),
                )
            })
            .collect()
    }

    /// The exported ad serves well; its lookalike is the one that trails. The rows must pause the
    /// lookalike with its own content and leave the exported ad alone.
    fn lookalike_trails(
        change: impl FnOnce(&mut crate::perf::AdPerf),
    ) -> Vec<(String, String, String)> {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(old.clone());
        let mut base = live_of(old);
        let mut lookalike = report_ad(&base, "2", None, LiveStatus::Enabled, (2_500, 100));
        change(&mut lookalike);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 100)),
            lookalike,
        ];
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Enabled"), 1, "{rows:?}");
        paused_ads(&rows)
    }

    #[test]
    fn same_texts_on_another_url_is_not_the_exported_ad() {
        let paused = lookalike_trails(|ad| ad.final_url = "https://x.com/outra".into());
        assert_eq!(
            paused,
            [("Velho".into(), "https://x.com/outra".into(), String::new())]
        );
    }

    #[test]
    fn same_texts_with_other_pins_is_not_the_exported_ad() {
        let paused = lookalike_trails(|ad| ad.headlines[0].pin = Some(2));
        assert_eq!(
            paused,
            [("Velho".into(), "https://vinellu.com/app".into(), "2".into())]
        );
    }

    #[test]
    fn a_report_url_that_spells_the_page_another_way_is_still_the_exported_ad() {
        let paused = lookalike_trails(|ad| ad.final_url = "https://VINELLU.com/app/".into());
        assert!(paused.is_empty(), "{paused:?}");
        let paused = lookalike_trails(|ad| ad.final_url.clear());
        assert!(
            paused.is_empty(),
            "no URL column: the texts decide, {paused:?}"
        );
    }

    #[test]
    fn an_already_paused_baseline_ad_frees_no_slot() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let mut lookalike = report_ad(&base, "2", None, LiveStatus::Enabled, (2_500, 100));
        lookalike.final_url = "https://x.com/outra".into();
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Paused, (1_000, 100)),
            lookalike,
            report_ad(
                &base,
                "3",
                Some(&["Dois"]),
                LiveStatus::Enabled,
                (1_000, 100),
            ),
            report_ad(
                &base,
                "4",
                Some(&["Tres"]),
                LiveStatus::Enabled,
                (1_000, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let rows = ad_rows(&new, &base);
        // Three serve: the lookalike is paused, the new ad takes its place, so three still serve.
        assert_eq!(status_count(&rows, "Enabled"), 1, "{rows:?}");
        assert_eq!(
            paused_ads(&rows),
            [("Velho".into(), "https://x.com/outra".into(), String::new())],
            "the lookalike is the ad that goes, not the paused baseline"
        );
    }

    #[test]
    fn a_replaced_ad_that_the_report_shows_paused_is_not_tested() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = vec![report_ad(&base, "1", None, LiveStatus::Paused, (1_000, 10))];
        put_ads(&mut base, ads);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert!(
            items
                .iter()
                .all(|d| !matches!(d, Dropped::AdTest { .. } | Dropped::Ad { .. })),
            "{items:?}"
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(
            (
                status_count(&rows, "Enabled"),
                status_count(&rows, "Paused")
            ),
            (1, 0)
        );
    }

    #[test]
    fn one_serving_ad_in_the_report_still_runs_as_a_test() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(with_ad(&["Novo"], &[]));
        let mut base = live_of(old);
        let ads = vec![report_ad(
            &base,
            "1",
            None,
            LiveStatus::Enabled,
            (1_000, 10),
        )];
        put_ads(&mut base, ads);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            items
                .iter()
                .filter(|d| matches!(d, Dropped::AdTest { .. }))
                .count(),
            1
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(
            (
                status_count(&rows, "Enabled"),
                status_count(&rows, "Paused")
            ),
            (1, 0)
        );
    }

    fn app_with(headlines: &[&str]) -> Campaign {
        let mut c = app_campaign();
        c.name = "Catalogo".into();
        c.asset_groups[0].headlines = texts(headlines);
        c
    }

    #[test]
    fn a_replaced_app_ad_is_paused_and_a_kept_one_is_not() {
        let rows = ad_rows(
            &Account {
                brand_kit: None,
                campaigns: vec![app_with(&["Novo"])],
            },
            &{
                let mut b = live(
                    vec![app_with(&["Velho"])],
                    &[("Catalogo", LiveStatus::Enabled)],
                );
                b.baseline.brand_kit = None;
                b
            },
        );
        let p = rows
            .iter()
            .find(|r| cell(r, "Status") == "Paused")
            .expect("paused ad");
        assert_eq!(cell(p, "Ad type"), "App ad for installs");
        assert_eq!(cell(p, "Ad Group"), "tintos");
        assert_eq!(cell(p, "Headline 1"), "Velho");
        let same = ad_rows(
            &Account {
                brand_kit: None,
                campaigns: vec![app_with(&["Igual"])],
            },
            &live(
                vec![app_with(&["Igual"])],
                &[("Catalogo", LiveStatus::Enabled)],
            ),
        );
        assert!(
            same.iter().all(|r| cell(r, "Status") == "Enabled"),
            "{same:?}"
        );
    }

    /// What the reports say about the asset group "tintos" of the App campaign "Catalogo": its
    /// conversions, the texts rated Low and whether the campaign is thin.
    fn app_report(base: &mut Live, conversions: f64, low: &[&str], thin: bool) {
        with_low_texts(base, low);
        let p = &mut base.performance.campaigns[0];
        p.thin = thin;
        p.ad_groups[0].metrics = Some(crate::perf::Metrics {
            impressions: 90_000,
            clicks: 4_000,
            conversions,
            ..Default::default()
        });
    }

    fn app_base(headlines: &[&str]) -> Live {
        let mut b = live(
            vec![app_with(headlines)],
            &[("Catalogo", LiveStatus::Enabled)],
        );
        b.baseline.brand_kit = None;
        b
    }

    fn app_account(headlines: &[&str]) -> Account {
        Account {
            brand_kit: None,
            campaigns: vec![app_with(headlines)],
        }
    }

    #[test]
    fn an_app_ad_from_the_ads_report_with_no_final_url_is_the_live_ad_paused() {
        let mut base = app_base(&["Velho"]);
        let csv = "Ads report\nOct 3, 2026 - Oct 5, 2026\nAd status,Ad ID,Final URL,Headline 1,Description 1,Campaign,Ad group,Ad type,Impr.,Clicks,Conversions\nEnabled,11,--,Ao vivo,Texto vivo,Catalogo,tintos,App ad,100,5,1\n";
        base.performance = crate::perf::digest(
            &[("ads.csv".into(), crate::perf::read_table(csv.as_bytes()))],
            &base.baseline,
        );
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        let live: Vec<_> = items
            .iter()
            .filter_map(|d| match d {
                Dropped::AssetAd { live, .. } => Some(live),
                _ => None,
            })
            .collect();
        assert_eq!(live.len(), 1, "{items:?}");
        assert_eq!(live[0].len(), 1);
        assert!(live[0][0].final_url.is_empty());
        let rows = ad_rows(&new, &base);
        let paused: Vec<_> = rows
            .iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .collect();
        assert_eq!(paused.len(), 1);
        assert_eq!(cell(paused[0], "Ad type"), "App ad for installs");
        assert_eq!(cell(paused[0], "Headline 1"), "Ao vivo");
        assert_eq!(cell(paused[0], "Final URL"), "");
    }

    fn count_of(items: &[Dropped], f: fn(&Dropped) -> bool) -> usize {
        items.iter().filter(|d| f(d)).count()
    }

    fn is_held(d: &Dropped) -> bool {
        matches!(d, Dropped::AppAdHeld { .. })
    }

    fn is_asset_ad(d: &Dropped) -> bool {
        matches!(d, Dropped::AssetAd { .. })
    }

    #[test]
    fn a_converting_app_ad_with_low_texts_is_held() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], false);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (1, 0),
            "{items:?}"
        );
        let rows = ad_rows(&new, &base);
        assert!(rows.is_empty(), "no ad row, new or paused: {rows:?}");
    }

    #[test]
    fn an_app_ad_with_low_texts_under_the_conversion_bar_is_swapped() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, AD_JUDGE_CONVERSIONS - 1.0, &["Velho"], false);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (0, 1)
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(
            (
                status_count(&rows, "Enabled"),
                status_count(&rows, "Paused")
            ),
            (1, 1)
        );
    }

    #[test]
    fn a_converting_app_ad_in_a_thin_campaign_is_swapped() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], true);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (0, 1)
        );
    }

    #[test]
    fn a_converting_app_group_with_no_low_text_is_swapped() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &[], false);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (0, 1)
        );
    }

    #[test]
    fn a_converting_app_ad_named_by_a_trailing_ad_finding_is_swapped() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], false);
        let ad = |id: &str, conversions: f64| {
            let mut a = crate::perf::AdPerf {
                id: id.into(),
                status: Some(LiveStatus::Enabled),
                ..Default::default()
            };
            a.metrics.impressions = 5_000;
            a.metrics.clicks = 200;
            a.metrics.conversions = conversions;
            a
        };
        base.performance.campaigns[0].ad_groups[0].ads = vec![ad("1", 40.0), ad("2", 4.0)];
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (0, 1),
            "{items:?}"
        );
    }

    /// The report lists these texts of the group "tintos" as headlines the ad serves now, none rated.
    fn live_headlines(base: &mut Live, shown: &[(&str, Option<LiveStatus>)]) {
        let assets = shown
            .iter()
            .map(|(t, status)| crate::perf::AssetPerf {
                text: (*t).into(),
                kind: "Headline".into(),
                label: crate::perf::AssetLabel::Learning,
                label_text: String::new(),
                impressions: 10,
                clicks: 0,
                cost: Cents(0),
                conversions: 0.0,
                ctr_pct: None,
                pinned: None,
                status: *status,
            })
            .collect();
        base.performance.campaigns[0].ad_groups[0].assets = assets;
    }

    fn held_edited(items: &[Dropped]) -> Vec<bool> {
        items
            .iter()
            .filter_map(|d| match d {
                Dropped::AppAdHeld { edited, .. } => Some(*edited),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_app_ad_with_every_baseline_text_still_live_is_held_as_before() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], false);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(held_edited(&items), [false], "{items:?}");
    }

    #[test]
    fn an_app_ad_whose_low_text_was_swapped_in_google_ads_is_held_as_edited() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &[], false);
        live_headlines(
            &mut base,
            &[
                ("Velho", Some(LiveStatus::Paused)),
                ("Trocado a mao", Some(LiveStatus::Enabled)),
            ],
        );
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(held_edited(&items), [true], "{items:?}");
        assert_eq!(count_of(&items, is_asset_ad), 0, "{items:?}");
        let rows = ad_rows(&new, &base);
        assert!(rows.is_empty(), "no new ad, no paused one: {rows:?}");
        assert_eq!(
            held_ads(&base, &Guardrails::default(), &new),
            [(normalize("Catalogo"), normalize("tintos"))]
        );
    }

    #[test]
    fn a_report_that_lists_no_text_the_baseline_lacks_does_not_make_an_app_ad_edited() {
        let mut base = app_base(&["Velho", "Outro"]);
        app_report(&mut base, 6596.0, &[], false);
        live_headlines(&mut base, &[("Velho", None)]);
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(held_edited(&items), Vec::<bool>::new(), "{items:?}");
        assert_eq!(count_of(&items, is_asset_ad), 1, "{items:?}");
    }

    #[test]
    fn the_conversions_of_an_app_group_come_from_its_ads_without_a_group_report() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 0.0, &["Velho"], false);
        let g = &mut base.performance.campaigns[0].ad_groups[0];
        g.metrics = None;
        let mut ad = crate::perf::AdPerf {
            status: Some(LiveStatus::Enabled),
            ..Default::default()
        };
        ad.metrics.conversions = 6596.0;
        g.ads = vec![ad];
        let new = app_account(&["Novo"]);
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(count_of(&items, is_held), 1, "{items:?}");
    }

    #[test]
    fn a_converting_demand_gen_ad_with_low_texts_is_still_paused() {
        let feed = |h: &str| {
            let mut c = app_with(&[h]);
            c.kind = CampaignKind::DemandGen;
            c
        };
        let mut base = live(vec![feed("Velho")], &[("Catalogo", LiveStatus::Enabled)]);
        base.baseline.brand_kit = None;
        app_report(&mut base, 6596.0, &["Velho"], false);
        let new = Account {
            brand_kit: None,
            campaigns: vec![feed("Novo")],
        };
        let items = dropped_items(&base, &Guardrails::default(), &new);
        assert_eq!(
            (count_of(&items, is_held), count_of(&items, is_asset_ad)),
            (0, 1)
        );
        let rows = ad_rows(&new, &base);
        assert_eq!(status_count(&rows, "Paused"), 1, "{rows:?}");
    }

    #[test]
    fn restore_held_ads_puts_the_baseline_app_texts_back() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], false);
        let mut account = app_account(&["Novo"]);
        account.campaigns[0].asset_groups[0].descriptions = texts(&["Outra descricao"]);
        restore_held_ads(&base, &Guardrails::default(), &mut account, true);
        let g = &account.campaigns[0].asset_groups[0];
        let before = &base.baseline.campaigns[0].asset_groups[0];
        assert_eq!(g.headlines, before.headlines);
        assert_eq!(g.descriptions, before.descriptions);
        assert_eq!(
            count_of(
                &dropped_items(&base, &Guardrails::default(), &account),
                is_held
            ),
            0
        );
    }

    #[test]
    fn restore_held_ads_puts_an_app_hold_back_even_when_search_holds_are_not() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 6596.0, &["Velho"], false);
        let mut account = app_account(&["Novo"]);
        restore_held_ads(&base, &Guardrails::default(), &mut account, false);
        assert_eq!(
            account.campaigns[0].asset_groups[0].headlines,
            base.baseline.campaigns[0].asset_groups[0].headlines
        );
    }

    #[test]
    fn restore_held_ads_keeps_the_planned_search_ad_when_the_layout_exported_it() {
        let (base, mut account) = held_and_free(kit_of("Kit velho", 14, 3));
        let planned = account.clone();
        restore_held_ads(&base, &Guardrails::default(), &mut account, false);
        assert_eq!(account, planned);
    }

    #[test]
    fn restore_held_ads_leaves_a_swapped_app_group_alone() {
        let mut base = app_base(&["Velho"]);
        app_report(&mut base, 2.0, &["Velho"], false);
        let mut account = app_account(&["Novo"]);
        restore_held_ads(&base, &Guardrails::default(), &mut account, true);
        assert_eq!(
            account.campaigns[0].asset_groups[0].headlines,
            texts(&["Novo"])
        );
    }

    fn kit_of(prefix: &str, headlines: usize, descriptions: usize) -> BrandKit {
        let list = |n: usize, what: &str| -> Vec<String> {
            (0..n).map(|i| format!("{prefix} {what} {i}")).collect()
        };
        BrandKit {
            differentiators: vec![],
            headlines: list(headlines, "h"),
            descriptions: list(descriptions, "d"),
        }
    }

    /// A group serving three enabled ads takes no new ad: any rewrite of it is held for room.
    fn three_serving_ads(base: &mut Live) {
        let ads = vec![
            report_ad(base, "1", None, LiveStatus::Enabled, (1_000, 10)),
            report_ad(base, "2", Some(&["Dois"]), LiveStatus::Enabled, (1_000, 10)),
            report_ad(base, "3", Some(&["Tres"]), LiveStatus::Enabled, (1_000, 10)),
        ];
        put_ads(base, ads);
    }

    /// What the next run reads as live: the account the run exported.
    fn next_baseline(account: &Account, base: &Live) -> Live {
        Live {
            baseline: account.clone(),
            performance: base.performance.clone(),
        }
    }

    fn rsa_row<'a>(
        rows: &'a [BTreeMap<String, String>],
        group: &str,
    ) -> &'a BTreeMap<String, String> {
        row(rows, |r| cell(r, "Ad Group") == group).expect("an RSA row")
    }

    /// The Headline N, Description N and pin cells of an exported RSA row.
    fn ad_cells(r: &BTreeMap<String, String>) -> Vec<String> {
        let headlines = (1..=15).flat_map(|i| {
            [
                cell(r, &format!("Headline {i}")),
                cell(r, &format!("Headline {i} position")),
            ]
        });
        let descriptions = (1..=4).flat_map(|i| {
            [
                cell(r, &format!("Description {i}")),
                cell(r, &format!("Description {i} position")),
            ]
        });
        headlines.chain(descriptions).collect()
    }

    /// "tintos" is held for room (key off) and "brancos" has no Ads report, so it runs as a test.
    fn held_and_free(old_kit: BrandKit) -> (Live, Account) {
        let mut c = search(
            "Catalogo",
            &[("tintos", &["malbec"]), ("brancos", &["chardonnay"])],
        );
        let ad = |h: &[&str], pins: &[(&str, u8)]| Rsa {
            headlines: texts(h),
            descriptions: texts(&["Desc um"]),
            headline_pins: pins
                .iter()
                .map(|(t, p)| Pin {
                    text: (*t).into(),
                    position: *p,
                })
                .collect(),
            ..Default::default()
        };
        c.ad_groups[0].rsa = ad(&["Velho tintos", "Fixo"], &[("Fixo", 1)]);
        c.ad_groups[1].rsa = ad(&["Velho brancos"], &[]);
        let mut base = live(vec![c.clone()], &[("Catalogo", LiveStatus::Enabled)]);
        base.baseline.brand_kit = Some(old_kit);
        three_serving_ads(&mut base);
        c.ad_groups[0].rsa = ad(&["Novo tintos"], &[]);
        c.ad_groups[1].rsa = ad(&["Novo brancos"], &[]);
        let account = Account {
            brand_kit: Some(kit_of("Kit novo", 14, 3)),
            campaigns: vec![c],
        };
        (base, account)
    }

    #[test]
    fn restore_held_ads_keeps_the_brand_kit_the_held_ad_ran_with() {
        let old_kit = kit_of("Kit velho", 14, 3);
        let new_kit = kit_of("Kit novo", 14, 3);
        let (base, mut account) = held_and_free(old_kit.clone());
        let guard = Guardrails::default();
        let held = held_ads(&base, &guard, &account);
        assert_eq!(held, vec![(normalize("Catalogo"), normalize("tintos"))]);
        restore_held_ads(&base, &guard, &mut account, true);

        let ran = merged_or_plain(&base.baseline.campaigns[0].ad_groups[0].rsa, Some(&old_kit));
        assert_eq!(ran.headlines.len(), 15);
        let tintos = &account.campaigns[0].ad_groups[0];
        let merged = merge_rsa(&tintos.rsa, &new_kit);
        assert_eq!(merged, ran, "the held ad is the one the baseline exported");
        assert_eq!(
            merged.headline_pins[1],
            Some(1),
            "the pin stays on its text"
        );
        assert!(
            merged
                .headlines
                .iter()
                .chain(&merged.descriptions)
                .all(|t| !t.starts_with("Kit novo")),
            "{merged:?}"
        );
        let brancos = merge_rsa(&account.campaigns[0].ad_groups[1].rsa, &new_kit);
        assert_eq!(brancos.headlines[0], "Novo brancos");
        assert_eq!(brancos.headlines[1], "Kit novo h 0");

        let next = next_baseline(&account, &base);
        let items = dropped_items(&next, &guard, &account);
        assert!(
            items.is_empty(),
            "an unchanged next run changes nothing: {items:?}"
        );
        let input = crate::testutil::input();
        let mut again = account.clone();
        again.brand_kit = Some(kit_of("Kit terceiro", 14, 3));
        for plan in [&account, &again] {
            let rows = ad_rows_with(&input, plan, &next);
            let want = ad_cells(rsa_row(
                &ad_rows_with(&input, &base.baseline, &base),
                "tintos",
            ));
            assert_eq!(ad_cells(rsa_row(&rows, "tintos")), want);
            assert!(cell(rsa_row(&rows, "tintos"), "Headline 2").starts_with("Fixo"));
            assert_eq!(cell(rsa_row(&rows, "tintos"), "Headline 2 position"), "1");
        }
    }

    #[test]
    fn restore_held_ads_adds_no_new_kit_text_to_a_short_held_ad() {
        let old_kit = kit();
        let mut c = with_ad(&["Velho", "Fixo"], &[("Fixo", 2)]);
        let mut base = live_of(c.clone());
        base.baseline.brand_kit = Some(old_kit.clone());
        three_serving_ads(&mut base);
        c.ad_groups[0].rsa.headlines = texts(&["Novo"]);
        c.ad_groups[0].rsa.headline_pins.clear();
        let new_kit = kit_of("Kit novo", 5, 3);
        let mut account = Account {
            brand_kit: Some(new_kit.clone()),
            campaigns: vec![c],
        };
        let guard = Guardrails::default();
        restore_held_ads(&base, &guard, &mut account, true);

        let ran = merged_or_plain(&base.baseline.campaigns[0].ad_groups[0].rsa, Some(&old_kit));
        assert_eq!((ran.headlines.len(), ran.descriptions.len()), (3, 2));
        let g = &account.campaigns[0].ad_groups[0];
        assert_eq!(merge_rsa(&g.rsa, &new_kit), ran);

        let next = next_baseline(&account, &base);
        assert!(dropped_items(&next, &guard, &account).is_empty());
        let rows = ad_rows(&account, &next);
        let cells = ad_cells(rsa_row(&rows, "tintos"));
        let filled = cells.iter().filter(|c| !c.is_empty()).count();
        // Three headlines, two descriptions and the pin of "Fixo".
        assert_eq!(filled, 3 + 2 + 1, "{cells:?}");
    }

    // ---- a scope (--only-campaign, --only-group) ----

    fn scoped(base: &mut Live, campaigns: &[&str], groups: &[(&str, &str)]) {
        base.performance.scope = crate::perf::Scope {
            campaigns: campaigns.iter().map(|c| (*c).to_string()).collect(),
            groups: groups
                .iter()
                .map(|(campaign, group)| crate::perf::ScopedGroup {
                    campaign: (*campaign).into(),
                    group: (*group).into(),
                })
                .collect(),
        };
    }

    /// The Search campaign "Shop" with two groups, as it ran, with one more group enabled in the
    /// reports that the run does not know: "Old wines".
    fn shop_live() -> Live {
        let old = vec![search(
            "Shop",
            &[("Red wines", &["malbec"]), ("White wines", &["riesling"])],
        )];
        let mut base = live(old, &[("Shop", LiveStatus::Enabled)]);
        base.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "Old wines".into(),
            live_status: Some(LiveStatus::Enabled),
            ..Default::default()
        }];
        base
    }

    fn shop_account() -> Account {
        Account {
            brand_kit: None,
            campaigns: vec![search("Shop", &[("Red wines", &["malbec"])])],
        }
    }

    fn pauses_of_group(rows: &[BTreeMap<String, String>], group: &str) -> usize {
        rows.iter()
            .filter(|r| cell(r, "Ad Group") == group && cell(r, "Ad Group Status") == "Paused")
            .count()
    }

    #[test]
    fn a_stray_group_outside_a_group_only_scope_is_not_paused_and_inside_a_whole_scope_it_is() {
        let account = shop_account();
        let input = crate::testutil::input();
        let rows_of_file = |base: &Live| {
            let file = export_editor_live(&input, &account, Some(base)).unwrap();
            read_editor(&file.bytes).unwrap()
        };
        let mut base = shop_live();
        assert_eq!(
            pauses_of_group(&rows_of_file(&base), "Old wines"),
            1,
            "no scope"
        );
        scoped(&mut base, &["Shop"], &[]);
        assert_eq!(
            pauses_of_group(&rows_of_file(&base), "Old wines"),
            1,
            "whole campaign"
        );
        scoped(&mut base, &[], &[("Shop", "Red wines")]);
        let rows = rows_of_file(&base);
        assert_eq!(pauses_of_group(&rows, "Old wines"), 0, "{rows:?}");
        assert!(stray_groups(&base, &base.baseline.campaigns[0]).is_empty());
    }

    #[test]
    fn a_group_only_campaign_writes_its_group_and_nothing_of_the_campaign() {
        let mut base = shop_live();
        scoped(&mut base, &[], &[("Shop", "Red wines")]);
        let mut account = shop_account();
        account.campaigns[0].negatives = vec![keyword("free", MatchType::Phrase)];
        let mut input = crate::testutil::input();
        input.business.locations = vec!["Brazil".into()];
        let file = export_editor_live(&input, &account, Some(&base)).unwrap();
        let rows = read_editor(&file.bytes).unwrap();
        assert!(
            rows.iter().all(|r| !r.contains_key("Campaign Status")),
            "{rows:?}"
        );
        assert!(
            rows.iter().all(|r| !r.contains_key("Campaign Type")),
            "{rows:?}"
        );
        assert!(rows.iter().all(|r| !r.contains_key("Location")), "{rows:?}");
        assert!(rows.iter().all(|r| !r.contains_key("Budget")), "{rows:?}");
        assert!(
            rows.iter().all(|r| r.contains_key("Ad Group")),
            "no row of the campaign itself: {rows:?}"
        );
        assert!(
            rows.iter().any(|r| cell(r, "Ad Group") == "Red wines"),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|r| cell(r, "Keyword") == "malbec"),
            "{rows:?}"
        );
        // Without the scope the same account writes them all.
        let mut whole = shop_live();
        scoped(&mut whole, &["Shop"], &[]);
        let rows = read_editor(
            &export_editor_live(&input, &account, Some(&whole))
                .unwrap()
                .bytes,
        )
        .unwrap();
        assert!(
            rows.iter().any(|r| cell(r, "Campaign Type") == "Search"),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|r| cell(r, "Keyword") == "free"),
            "{rows:?}"
        );
        assert!(rows.iter().any(|r| r.contains_key("Location")), "{rows:?}");
    }

    #[test]
    fn a_group_only_campaign_the_plan_left_out_has_its_groups_paused_and_never_the_campaign() {
        let mut base = shop_live();
        scoped(&mut base, &[], &[("Shop", "Red wines")]);
        base.baseline.campaigns[0].ad_groups.truncate(1);
        let other = Account {
            brand_kit: None,
            campaigns: vec![search("Elsewhere", &[("x", &["y"])])],
        };
        let input = crate::testutil::input();
        let rows = read_editor(
            &export_editor_live(&input, &other, Some(&base))
                .unwrap()
                .bytes,
        )
        .unwrap();
        assert_eq!(pauses_of_group(&rows, "Red wines"), 1, "{rows:?}");
        assert_eq!(
            pauses_of_group(&rows, "Old wines"),
            0,
            "outside the scope: {rows:?}"
        );
        assert!(
            rows.iter()
                .filter(|r| cell(r, "Campaign") == "Shop")
                .all(|r| cell(r, "Campaign Status").is_empty()),
            "the campaign is not paused: {rows:?}"
        );
        // Whole campaign: the plan leaving it out pauses the campaign as it always did.
        let mut whole = shop_live();
        scoped(&mut whole, &["Shop"], &[]);
        let rows = read_editor(
            &export_editor_live(&input, &other, Some(&whole))
                .unwrap()
                .bytes,
        )
        .unwrap();
        assert!(
            rows.iter()
                .any(|r| cell(r, "Campaign") == "Shop" && cell(r, "Campaign Status") == "Paused"),
            "{rows:?}"
        );
    }

    fn status_rows(file: &CsvFile) -> Vec<BTreeMap<String, String>> {
        read_editor(&file.bytes).unwrap()
    }

    /// `comunidade_base` where the video ad 1002 runs the texts of the image ad 1001.
    fn video_built_from_the_image_ad() -> Live {
        let mut base = comunidade_base();
        let ads = &mut base.performance.campaigns[0].ad_groups[0].ads;
        ads[1].headlines = ads[0].headlines.clone();
        ads[1].descriptions = ads[0].descriptions.clone();
        base
    }

    #[test]
    fn a_replaced_demand_gen_ad_is_paused_by_the_second_file() {
        let base = video_built_from_the_image_ad();
        let new = feed_account("https://vinellu.com/ofertas");
        let input = crate::testutil::input();
        let main = export_editor_live(&input, &new, Some(&base)).unwrap();
        assert_eq!(main.name, EDITOR_FILE);
        let in_main = status_rows(&main);
        assert!(
            in_main
                .iter()
                .all(|r| !(cell(r, "Status") == "Paused" && r.contains_key("Ad type"))),
            "{in_main:?}"
        );
        assert!(in_main.iter().any(|r| cell(r, "Status") == "Enabled"));
        let later = export_editor_pauses(&input, &new, Some(&base)).unwrap();
        assert_eq!(later.name, PAUSE_FILE);
        assert_eq!(header_of(&later), header_of(&main));
        let rows = status_rows(&later);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(cell(&rows[0], "Status"), "Paused");
        assert_eq!(cell(&rows[0], "Ad type"), "Demand Gen image ad");
        assert_eq!(cell(&rows[0], "Headline 1"), "Comunidade H1001");
    }

    #[test]
    fn a_replaced_app_ad_is_paused_by_the_second_file() {
        let mut base = app_base(&["Velho"]);
        set_live_ads_of(
            &mut base,
            "Catalogo",
            vec![live_ad("1001", "App ad", "", LiveStatus::Enabled)],
        );
        let new = app_account(&["Novo"]);
        let input = crate::testutil::input();
        let main = export_editor_live(&input, &new, Some(&base)).unwrap();
        assert!(
            status_rows(&main)
                .iter()
                .all(|r| cell(r, "Status") != "Paused")
        );
        let rows = status_rows(&export_editor_pauses(&input, &new, Some(&base)).unwrap());
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(cell(&rows[0], "Ad type"), "App ad for installs");
        assert_eq!(cell(&rows[0], "Status"), "Paused");
    }

    #[test]
    fn search_ad_pauses_stay_in_the_editor_file() {
        let old = with_ad(&["Velho"], &[]);
        let new = account_with(old.clone());
        let mut base = live_of(old);
        let ads = vec![
            report_ad(&base, "1", None, LiveStatus::Enabled, (1_000, 100)),
            report_ad(
                &base,
                "2",
                Some(&["Outro"]),
                LiveStatus::Enabled,
                (2_500, 100),
            ),
        ];
        put_ads(&mut base, ads);
        let input = crate::testutil::input();
        let main = export_editor_live(&input, &new, Some(&base)).unwrap();
        let paused: Vec<_> = status_rows(&main)
            .into_iter()
            .filter(|r| cell(r, "Status") == "Paused")
            .collect();
        assert_eq!(paused.len(), 1, "{paused:?}");
        assert!(export_editor_pauses(&input, &new, Some(&base)).is_none());
    }

    #[test]
    fn a_run_that_replaces_no_asset_ad_writes_no_pause_file() {
        let input = crate::testutil::input();
        let base = comunidade_base();
        let same = feed_account("https://vinellu.com");
        assert!(export_editor_pauses(&input, &same, Some(&base)).is_none());
        let new = feed_account("https://vinellu.com/ofertas");
        assert!(export_editor_pauses(&input, &new, None).is_none());
    }

    #[test]
    fn only_a_video_ad_with_the_texts_of_a_paused_image_ad_is_dependent() {
        for (base, dependent) in [(video_built_from_the_image_ad(), 1), (comunidade_base(), 0)] {
            let new = feed_account("https://vinellu.com/ofertas");
            let items = dropped_items(&base, &Guardrails::default(), &new);
            let found = items
                .iter()
                .find_map(|d| match d {
                    Dropped::AssetAd { live, kept, .. } => Some((live, kept)),
                    _ => None,
                })
                .expect("an asset ad item");
            assert_eq!(found.1.len(), 1);
            assert_eq!(dependent_videos(found.0, found.1).len(), dependent);
        }
    }

    #[test]
    fn a_video_ad_with_no_texts_in_the_report_is_never_dependent() {
        let image = crate::perf::AdPerf::default();
        let video = crate::perf::AdPerf {
            ad_type: "Demand Gen video ad".into(),
            ..Default::default()
        };
        assert!(dependent_videos(&[&image], &[&video]).is_empty());
    }
}
