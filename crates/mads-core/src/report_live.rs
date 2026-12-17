//! The report sections of a `mads optimize` run: the data it learned from and what it changed.

use std::fmt::Write as _;

use crate::{
    google::{
        Account, AdGroup, AssetGroup, Campaign, CampaignKind, Cents, Dropped, Keyword,
        MAX_ENABLED_RSA, PAUSE_FILE, Pin, app_ad_hold, dependent_videos, dropped_items,
        gone_keywords, low_texts, normalize, outside_budgets, outside_to_pause, stray_in,
        unimported_keywords,
    },
    input::{Guardrails, page_key},
    perf::{
        AD_TEST_DAYS, AdPerf, DRIFT_SOURCE, Drift, JUDGE_CONVERSIONS, Live, LiveStatus,
        OutsideCampaign, Performance, THIN_CLICKS, THIN_DAYS,
    },
};

const LISTED: usize = 10;

/// Where the input of the run came from when `--business` replaced the base run's, and what changed.
fn business_file(md: &mut String, p: &Performance) {
    let Some(file) = &p.business_file else {
        return;
    };
    let _ = writeln!(
        md,
        "## Business file\n\nThe input of this run came from `{file}`.\n"
    );
    if p.business_changes.is_empty() {
        md.push_str("No top level key changed against the base run.\n\n");
        return;
    }
    md.push_str("Changed against the base run:\n\n");
    for change in &p.business_changes {
        let _ = writeln!(md, "- {change}");
    }
    md.push('\n');
}

pub(crate) fn performance(md: &mut String, live: &Live) {
    let p = &live.performance;
    business_file(md, p);
    md.push_str("## Performance data\n\n");
    if let Some(line) = scope_line(p) {
        let _ = writeln!(md, "{line}\n");
    }
    if let Some(w) = &p.window {
        let _ = writeln!(
            md,
            "Reports from {} to {} ({} days).\n",
            w.start, w.end, w.days
        );
    }
    for r in &p.reports {
        let _ = writeln!(md, "- `{}`: {:?}, {} rows", r.file, r.kind, r.rows);
    }
    for u in &p.unknown_files {
        let _ = writeln!(md, "- skipped `{u}`");
    }
    if let Some(file) = &p.app_events_file {
        let _ = writeln!(md, "- `{file}`: app events from the product analytics");
    }
    md.push('\n');
    // The scope line says it already: a scope forces the mode.
    if p.no_new_campaigns && p.scope.is_empty() {
        md.push_str("Mode: `--no-new-campaigns`, this run changes only the campaigns that already run. Budget left under `budget.daily` stays unused.\n\n");
    }
    if p.mixed_windows {
        md.push_str("The reports cover different dates, so their numbers do not add up: the cost hidden from search terms is left out. Export them again for the same dates.\n\n");
    }
    let left: Vec<&str> = p
        .ignored_campaigns
        .iter()
        .filter(|n| !p.is_paused_outside(n) && p.planned_outside_budget(n).is_none())
        .map(String::as_str)
        .collect();
    if !left.is_empty() {
        let _ = writeln!(
            md,
            "Not part of this run, left as they are: {}.\n",
            left.join(", ")
        );
    }
    let thin: Vec<&str> = p
        .campaigns
        .iter()
        .filter(|c| c.thin)
        .map(|c| c.name.as_str())
        .collect();
    if !thin.is_empty() {
        let _ = writeln!(
            md,
            "Too little data to judge results (under {THIN_DAYS} days or {THIN_CLICKS} clicks, and under {JUDGE_CONVERSIONS} conversions), so only their structure changed: {}.\n",
            thin.join(", ")
        );
    }
    let untracked: Vec<&str> = p
        .campaigns
        .iter()
        .filter(|c| c.untracked)
        .map(|c| c.name.as_str())
        .collect();
    if !untracked.is_empty() {
        let _ = writeln!(
            md,
            "Check the conversion action of {}: it pays for clicks whose result Google Ads does not see, and automatic bidding learns nothing from them. For an App campaign that is the install event of its store. Pause it if that cannot be fixed.\n",
            untracked.join(", ")
        );
    }
    let findings = p.findings();
    if !findings.is_empty() {
        md.push_str("What the numbers say:\n\n");
        for f in findings {
            let _ = writeln!(md, "- {f}");
        }
        md.push('\n');
    }
    drift(md, &p.drift);
}

/// `--only-campaign` and `--only-group`: the first thing the report says about the run.
fn scope_line(p: &Performance) -> Option<String> {
    if p.scope.is_empty() {
        return None;
    }
    let mut flags = Vec::new();
    if !p.pause_outside_run.is_empty() {
        flags.push("--pause-outside-run");
    }
    if !p.outside_budget.is_empty() {
        flags.push("--outside-budget");
    }
    let tail = if flags.is_empty() {
        "Everything else is left as it is.".to_string()
    } else {
        format!(
            "Campaigns outside the scope are changed only by {}, and the report lists which ones.",
            flags.join(" and ")
        )
    };
    Some(format!(
        "This run is limited to: {}. {tail}",
        p.scope.describe()
    ))
}

/// What changed in Google Ads since the base run exported its account.
fn drift(md: &mut String, d: &Drift) {
    if d.is_empty() {
        return;
    }
    let _ = writeln!(
        md,
        "## Drift since the last run\n\nThe live account differs from what the last run exported. These were {DRIFT_SOURCE}: the reports cannot tell which. The budgets in this run start from the live ones.\n"
    );
    for line in d.lines() {
        let _ = writeln!(md, "- {line}");
    }
    if !d.ads.is_empty() {
        md.push_str(
            "\nAn ad listed on another page is the ad that runs. The pauses of this import target it, not the exported one. It may also be an older ad the last import left next to the new one.\n",
        );
    }
    md.push('\n');
}

/// What the new account changes in the live one. The reasons are in Budget and bids.
#[cfg(test)]
pub(crate) fn changes(
    md: &mut String,
    live: &Live,
    account: &Account,
    comma: bool,
    guard: &Guardrails,
) {
    changes_in(md, live, account, comma, guard, true);
}

/// `deferred`: the Editor-only layout, where the pause of a replaced App or Demand Gen ad is in
/// `PAUSE_FILE`, to import after the new ad posts. The drive-folders layout pauses no ad.
pub(crate) fn changes_in(
    md: &mut String,
    live: &Live,
    account: &Account,
    comma: bool,
    guard: &Guardrails,
    deferred: bool,
) {
    let replaced = replaced_ads(live, guard, account, deferred);
    md.push_str("## Changes\n\n");
    pictures_warning(md, &replaced);
    md.push_str("Compared with the account that ran. Each campaign rationale and CPC reason is in Budget and bids.\n\n");
    let old = &live.baseline.campaigns;
    for c in &account.campaigns {
        match old.iter().find(|o| same(&o.name, &c.name)) {
            None => {
                let _ = writeln!(md, "**{}**: new campaign.\n", c.name);
            }
            Some(o) => campaign(md, live, o, c, comma, &replaced),
        }
    }
    for line in unknown_live_ads(live, account) {
        let _ = writeln!(md, "{line}\n");
    }
    for o in old
        .iter()
        .filter(|o| !account.campaigns.iter().any(|c| same(&c.name, &o.name)))
    {
        if live.performance.scope.group_only(&o.name) {
            let _ = writeln!(md, "{}\n", dropped_scoped_groups(o));
            continue;
        }
        let _ = writeln!(
            md,
            "**{}**: dropped, paused by the Editor import.\n",
            o.name
        );
    }
    let videos = demand_gen_video_ads(live, account, &replaced);
    if !videos.is_empty() {
        md.push_str("Demand Gen video ads left out of the files:\n\n");
        for line in videos {
            let _ = writeln!(md, "- {line}");
        }
        md.push('\n');
    }
    for name in outside_to_pause(live, account) {
        let _ = writeln!(
            md,
            "**{name}**: outside this run, paused by the import (`--pause-outside-run`).\n"
        );
    }
    for (name, daily) in outside_budgets(live, account) {
        let now = daily.format_cpc(comma);
        let line = match live
            .performance
            .outside
            .iter()
            .find(|o| same(&o.name, name))
        {
            Some(OutsideCampaign {
                budget: Some(b), ..
            }) => {
                let was = Cents((b * 100.0).round() as u64).format_cpc(comma);
                format!("daily budget {was} to {now}")
            }
            _ => format!("daily budget set to {now}"),
        };
        let _ = writeln!(
            md,
            "**{name}**: outside this run, {line} by the import (`--outside-budget`).\n"
        );
    }
}

/// The warning at the top of Changes: a replaced App or Demand Gen ad posts with no pictures.
fn pictures_warning(md: &mut String, replaced: &Replaced) {
    if !replaced.deferred || replaced.groups.is_empty() {
        return;
    }
    let names: Vec<String> = replaced
        .groups
        .iter()
        .map(|(c, g)| format!("{c} / {g}"))
        .collect();
    let _ = writeln!(
        md,
        "> **Pictures first.** This run replaces the ad of these App and Demand Gen groups: {}. Google Ads Editor takes no pictures and no logo from a CSV, so each new ad fails to post until you attach them by hand in Editor (or create the ad through the Google Ads API). The old ads stay on until you import `google-ads/{PAUSE_FILE}`, the last step of How to import.\n",
        names.join(", ")
    );
}

/// The enabled Demand Gen video ads of the Ads report that the import does not pause, one line
/// each. The Editor file writes no new video ad row, and it never pauses a live video ad (a
/// replaced group lists it as `kept` in `Dropped::AssetAd`), so these keep serving as they are.
fn demand_gen_video_ads(live: &Live, account: &Account, replaced: &Replaced) -> Vec<String> {
    let mut out = Vec::new();
    for c in account
        .campaigns
        .iter()
        .filter(|c| c.kind == CampaignKind::DemandGen)
    {
        let Some(perf) = live.performance.campaign(&c.name) else {
            continue;
        };
        for g in &c.asset_groups {
            for p in perf.ad_groups.iter().filter(|p| same(&p.name, &g.name)) {
                for (ad, _) in p.serving_ads() {
                    let key = (normalize(&c.name), normalize(&g.name));
                    let paused = replaced
                        .asset_live
                        .iter()
                        .chain(&replaced.dependent)
                        .any(|(rc, rg, a)| (rc, rg) == (&key.0, &key.1) && a == ad);
                    if !paused && is_video_ad(ad) {
                        out.push(video_line(g, ad));
                    }
                }
            }
        }
    }
    out
}

/// Whether the Ads report types this ad as a video ad (the word video, accents folded).
fn is_video_ad(ad: &AdPerf) -> bool {
    crate::input::fold(&ad.ad_type).contains("video")
}

fn video_line(g: &AssetGroup, ad: &crate::perf::AdPerf) -> String {
    let id = crate::perf::ad_name(ad).map_or(String::new(), |n| format!(" {n}"));
    let page = if ad.final_url.trim().is_empty() {
        "with no final URL in the report".to_string()
    } else {
        format!("on {}", ad.final_url)
    };
    let action = if page_key(&ad.final_url) == page_key(&g.final_url) {
        "It is already on the planned page: check it still fits the new ad, or pause it by hand in Google Ads.".to_string()
    } else {
        format!(
            "Move it to {} or pause it by hand in Google Ads.",
            g.final_url
        )
    };
    format!(
        "{}: the Ads report lists an enabled Demand Gen video ad{id} {page}. The Editor file writes no new enabled `Demand Gen video ad` row, and this live video ad has no `Paused` row either, so it keeps serving as it is. {action}",
        g.name
    )
}

/// Demand Gen and App campaigns the reports show but whose live ads the Ads report does not
/// list: the Paused rows of their groups cannot name the live ad.
fn unknown_live_ads(live: &Live, account: &Account) -> Vec<String> {
    account
        .campaigns
        .iter()
        .filter(|c| matches!(c.kind, CampaignKind::DemandGen | CampaignKind::AppInstalls))
        .filter(|c| live.baseline.campaigns.iter().any(|o| same(&o.name, &c.name)))
        .filter_map(|c| live.performance.campaign(&c.name).map(|p| (c, p)))
        .filter(|(_, p)| p.ad_groups.iter().all(|g| g.ads.is_empty()))
        .map(|(c, _)| {
            format!(
                "**{}**: the reports show this campaign, but the Ads report lists no ad for it. Its live ads are unknown, so pause rows fall back to the last run.",
                c.name
            )
        })
        .collect()
}

/// A campaign kept only for some groups that the plan left out: the campaign stays as it is, and
/// the import pauses the groups of the scope.
fn dropped_scoped_groups(o: &Campaign) -> String {
    let names: Vec<&str> = o
        .ad_groups
        .iter()
        .map(|g| g.name.as_str())
        .chain(o.asset_groups.iter().map(|g| g.name.as_str()))
        .collect();
    format!(
        "**{}**: not in the plan. The campaign stays as it is, and the import pauses only its groups in this run's scope: {}.",
        o.name,
        names.join(", ")
    )
}

fn same(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b)
}

/// What the import does to the ad a group had.
#[derive(Clone, Copy, PartialEq)]
enum OldAd {
    /// Not replaced, or nothing to say.
    Kept,
    /// Replaced and paused: the same `Dropped::Ad` and `Dropped::AssetAd` the exporters write a
    /// `Paused` row for.
    Paused,
    /// A Search ad replaced as a test: the same `Dropped::AdTest` the exporters write no row for.
    Tested,
    /// A Search rewrite held back, `Dropped::AdHeld`: no exporter writes the new ad or a pause.
    /// `full` is the group having no room, otherwise `rewrite_only_on_findings` held it.
    Held { full: bool },
    /// An App ad that converts, with texts rated Low as its only finding, `Dropped::AppAdHeld`:
    /// no exporter writes a new ad or a pause, and the Low texts are for the operator to swap.
    AppKept,
    /// The same hold, `Dropped::AppAdHeld { edited: true }`: the live ad no longer has the texts the
    /// base run exported, so the operator changed it in Google Ads.
    AppEdited,
}

/// The groups whose ad the import replaces, keyed by campaign and group name, normalized, and
/// the live ads of a group that the import pauses (`Dropped::LiveAd`) with their first headline.
#[derive(Default)]
struct Replaced {
    old: Vec<(String, String, OldAd)>,
    live: Vec<(String, String, String)>,
    /// What the import pauses in an App or Demand Gen group, one line per live ad, or one line
    /// saying the Paused row falls back to the last run.
    asset: Vec<(String, String, String)>,
    /// The live ads of those groups, as the Editor file pauses them (`Dropped::AssetAd`).
    asset_live: Vec<(String, String, AdPerf)>,
    /// Deferred pauses: the pause rows are in `PAUSE_FILE`, not in the Editor file.
    deferred: bool,
    /// The campaign and group names of each replaced App or Demand Gen ad.
    groups: Vec<(String, String)>,
    /// The live video ads built from a live image ad that the import pauses.
    dependent: Vec<(String, String, AdPerf)>,
}

fn replaced_ads(live: &Live, guard: &Guardrails, account: &Account, deferred: bool) -> Replaced {
    let mut out = Replaced {
        deferred,
        ..Replaced::default()
    };
    for d in dropped_items(live, guard, account) {
        let (campaign, group, state) = match d {
            Dropped::Ad {
                campaign, group, ..
            } => (campaign, group.name.as_str(), OldAd::Paused),
            Dropped::AssetAd {
                campaign,
                group,
                live,
                kept,
            } => {
                let key = (normalize(&campaign.name), normalize(&group.name));
                for ad in &live {
                    out.asset_live
                        .push((key.0.clone(), key.1.clone(), (*ad).clone()));
                }
                out.groups.push((campaign.name.clone(), group.name.clone()));
                let dependent = if deferred {
                    dependent_videos(&live, &kept)
                } else {
                    Vec::new()
                };
                for ad in &dependent {
                    out.dependent
                        .push((key.0.clone(), key.1.clone(), (*ad).clone()));
                }
                for line in asset_ad_lines(group, (&live, &kept), &dependent, deferred) {
                    out.asset.push((key.0.clone(), key.1.clone(), line));
                }
                (campaign, group.name.as_str(), OldAd::Paused)
            }
            Dropped::AdTest { campaign, group } => (campaign, group.name.as_str(), OldAd::Tested),
            Dropped::AdHeld {
                campaign,
                group,
                full,
            } => (campaign, group.name.as_str(), OldAd::Held { full }),
            Dropped::AppAdHeld {
                campaign,
                group,
                edited,
            } => {
                let state = if edited {
                    OldAd::AppEdited
                } else {
                    OldAd::AppKept
                };
                (campaign, group.name.as_str(), state)
            }
            Dropped::LiveAd {
                campaign,
                group,
                ad,
            } => {
                let first = ad.headlines.first().map(|h| h.text.clone());
                out.live.push((
                    normalize(&campaign.name),
                    normalize(&group.name),
                    first.unwrap_or_default(),
                ));
                continue;
            }
            _ => continue,
        };
        out.old
            .push((normalize(&campaign.name), normalize(group), state));
    }
    out
}

/// One line per live ad the import pauses, by type, page and ad id, so the operator can check the
/// target, then one per live Demand Gen ad that stays on because the Editor file cannot write its
/// type. With no live ad in the reports the Paused row repeats the last run's ad.
fn asset_ad_lines(
    group: &AssetGroup,
    (live, kept): (&[&AdPerf], &[&AdPerf]),
    dependent: &[&AdPerf],
    deferred: bool,
) -> Vec<String> {
    let when = if deferred {
        format!("by the second import (`{PAUSE_FILE}`), after the new ad posts")
    } else {
        "by the import".to_string()
    };
    if live.is_empty() && kept.is_empty() {
        return vec![format!(
            "{}: the old ad is paused {when}. The Ads report lists no ad for this group, so the Paused row names the ad of the last run ({}) and may miss the live one",
            group.name, group.final_url
        )];
    }
    let line = |ad: &AdPerf, what: &str| {
        let ad_type = if ad.ad_type.is_empty() {
            "unknown type"
        } else {
            ad.ad_type.as_str()
        };
        let page = if ad.final_url.is_empty() {
            String::new()
        } else {
            format!(" on {}", ad.final_url)
        };
        let id = if ad.id.is_empty() {
            String::new()
        } else {
            format!(" (ad id {})", ad.id)
        };
        format!("{}: the live {ad_type}{page}{id} {what}", group.name)
    };
    let mut out: Vec<String> = live
        .iter()
        .map(|ad| line(ad, &format!("is paused {when}")))
        .collect();
    out.extend(kept.iter().map(|ad| {
        if dependent.iter().any(|d| std::ptr::eq(*d, *ad)) {
            line(ad, DEPENDENT_VIDEO)
        } else {
            line(
                ad,
                "stays on, because the Editor file cannot write that ad type and the import neither replaces nor pauses it",
            )
        }
    }));
    out
}

/// A live video ad with the texts of an image ad that the second import pauses. Editor matches
/// the pause by content and has no ad id, so the video ad may go with its parent.
const DEPENDENT_VIDEO: &str = "was built from the image ad above (same headlines and descriptions). Editor matches the pause by content, so the second import likely pauses it with that ad. After that import, check the status of this video ad in Google Ads and enable it there again if it was not meant to stop";

/// The lines of `asset` for a group.
fn asset_ads_paused(replaced: &Replaced, campaign: &str, group: &str) -> Vec<String> {
    let key = (normalize(campaign), normalize(group));
    replaced
        .asset
        .iter()
        .filter(|(c, g, _)| (c, g) == (&key.0, &key.1))
        .map(|(_, _, l)| l.clone())
        .collect()
}

fn old_ad(replaced: &Replaced, campaign: &str, group: &str) -> OldAd {
    let key = (normalize(campaign), normalize(group));
    replaced
        .old
        .iter()
        .find(|(c, g, _)| (c, g) == (&key.0, &key.1))
        .map_or(OldAd::Kept, |r| r.2)
}

/// The live ads of the group that the import pauses, one line each.
fn live_ads_paused(replaced: &Replaced, campaign: &str, group: &str) -> Vec<String> {
    let key = (normalize(campaign), normalize(group));
    replaced
        .live
        .iter()
        .filter(|(c, g, _)| (c, g) == (&key.0, &key.1))
        .map(|(_, _, first)| {
            format!("{group}: the live ad `{first}` is paused by the import, it is not the ad this run exported")
        })
        .collect()
}

/// What the account has that no run decided: a bid strategy changed by hand, and ad groups of an
/// older import still serving.
fn by_hand(live: &Live, o: &Campaign, c: &Campaign) -> Vec<String> {
    let mut out = Vec::new();
    let label = c.bid_strategy.label();
    if let Some(p) = live
        .performance
        .campaign(&c.name)
        .filter(|p| p.bids_unlike(label))
    {
        out.push(format!(
            "bids with `{}` in Google Ads, not {label}: the import leaves the strategy as it is, and the ad group CPCs of this run only count under Manual CPC",
            p.bid_strategy
        ));
    }
    out.extend(stray_lines(live, o, c));
    out
}

fn stray_lines(live: &Live, o: &Campaign, c: &Campaign) -> Vec<String> {
    let mut out = Vec::new();
    for d in stray_in(live, o, c) {
        if let Dropped::AdGroup { name, .. } | Dropped::AssetGroup { name, .. } = d {
            out.push(format!(
                "ad group {name} serves in Google Ads and is not part of this run: paused by the import"
            ));
        }
    }
    out
}

fn campaign(
    md: &mut String,
    live: &Live,
    o: &Campaign,
    c: &Campaign,
    comma: bool,
    replaced: &Replaced,
) {
    // A campaign kept only for some groups is not written: it keeps its status, budget, bids
    // and campaign negatives, so the report says nothing of them.
    let group_only = live.performance.scope.group_only(&c.name);
    let paused = !group_only
        && live
            .performance
            .campaign(&c.name)
            .is_some_and(|p| p.live_status == Some(LiveStatus::Paused));
    let mut lines = if group_only {
        stray_lines(live, o, c)
    } else {
        by_hand(live, o, c)
    };
    if o.daily_budget != c.daily_budget && !group_only {
        lines.push(format!(
            "daily budget {} to {}",
            o.daily_budget.format_cpc(comma),
            c.daily_budget.format_cpc(comma)
        ));
    }
    for g in &c.ad_groups {
        match o.ad_groups.iter().find(|x| same(&x.name, &g.name)) {
            None => lines.push(format!("new ad group {}", g.name)),
            Some(x) => {
                let gone = paused_keywords(live, o, x, g);
                let old_ad = old_ad(replaced, &c.name, &g.name);
                lines.extend(group(x, g, comma, &gone, old_ad));
                lines.extend(unimported_line(live, &c.name, g));
                lines.extend(live_ads_paused(replaced, &c.name, &g.name));
            }
        }
    }
    for x in o
        .ad_groups
        .iter()
        .filter(|x| !c.ad_groups.iter().any(|g| same(&g.name, &x.name)))
    {
        lines.push(format!("ad group {} dropped, paused by the import", x.name));
    }
    lines.extend(asset_groups(live, o, c, replaced));
    if !group_only {
        lines.extend(negatives("campaign", &o.negatives, &c.negatives));
    }
    let head = if paused {
        format!("**{}** is paused in Google Ads and comes enabled", c.name)
    } else {
        format!("**{}**", c.name)
    };
    if lines.is_empty() {
        let _ = writeln!(md, "{head}: no change.\n");
        return;
    }
    let _ = writeln!(md, "{head}\n");
    for l in lines {
        let _ = writeln!(md, "- {l}");
    }
    md.push('\n');
}

/// Asset groups of image and app campaigns: Editor pauses the dropped ones like ad groups.
fn asset_groups(live: &Live, o: &Campaign, c: &Campaign, replaced: &Replaced) -> Vec<String> {
    let mut out = Vec::new();
    for g in &c.asset_groups {
        match o.asset_groups.iter().find(|x| same(&x.name, &g.name)) {
            None => out.push(format!("new asset group {}", g.name)),
            Some(_) if old_ad(replaced, &c.name, &g.name) == OldAd::AppKept => {
                out.push(app_ad_kept(live, &c.name, &g.name));
            }
            Some(_) if old_ad(replaced, &c.name, &g.name) == OldAd::AppEdited => {
                out.push(app_ad_edited(&g.name));
            }
            // The plan sent the texts back as they ran: nothing is rewritten, but the Low ones
            // still wait for the operator.
            Some(_)
                if old_ad(replaced, &c.name, &g.name) == OldAd::Kept
                    && app_ad_hold(live, c.kind, &c.name, &g.name) =>
            {
                out.push(app_ad_kept(live, &c.name, &g.name));
            }
            Some(x) => {
                if c.kind == CampaignKind::DemandGen {
                    // An App ad links to the store, so its URL is not a page the plan moved.
                    out.extend(url_move(&g.name, &x.final_url, &g.final_url));
                }
                out.extend(asset_texts(x, g));
                if old_ad(replaced, &c.name, &g.name) == OldAd::Paused {
                    let lines = asset_ads_paused(replaced, &c.name, &g.name);
                    if lines.is_empty() {
                        out.push(old_ad_paused(&g.name));
                    }
                    out.extend(lines);
                }
            }
        }
    }
    for x in o
        .asset_groups
        .iter()
        .filter(|x| !c.asset_groups.iter().any(|g| same(&g.name, &x.name)))
    {
        out.push(format!(
            "asset group {} dropped, paused by the import",
            x.name
        ));
    }
    out
}

/// The keywords the import pauses in a kept ad group, as `text (match)`: the same ones
/// `dropped_items` hands to the exporters.
fn paused_keywords(live: &Live, old: &Campaign, o: &AdGroup, g: &AdGroup) -> Vec<String> {
    gone_keywords(live, old, o, g)
        .into_iter()
        .map(|(text, m)| format!("`{text}` ({})", m.label()).to_lowercase())
        .collect()
}

/// Keywords the plan carries that an earlier run proposed and the account never took: the export
/// leaves them out, and the operator can add one back on purpose.
fn unimported_line(live: &Live, campaign: &str, g: &AdGroup) -> Option<String> {
    const EXAMPLES: usize = 5;
    let left = unimported_keywords(live, campaign, g);
    if left.is_empty() {
        return None;
    }
    let shown: Vec<String> = left
        .iter()
        .take(EXAMPLES)
        .map(|(text, m)| format!("`{text}` ({})", m.label()).to_lowercase())
        .collect();
    let more = left.len().saturating_sub(EXAMPLES);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    Some(format!(
        "{}: {} keywords left out, proposed before and never imported {}{tail}",
        g.name,
        left.len(),
        list(&shown)
    ))
}

fn group(o: &AdGroup, g: &AdGroup, comma: bool, gone: &[String], old_ad: OldAd) -> Vec<String> {
    let mut out = Vec::new();
    if o.default_cpc != g.default_cpc {
        out.push(format!(
            "{}: CPC {} to {}",
            g.name,
            o.default_cpc.format_cpc(comma),
            g.default_cpc.format_cpc(comma)
        ));
    }
    let (added, _) = diff(&o.keywords, &g.keywords);
    if !added.is_empty() {
        out.push(format!("{}: keywords added {}", g.name, list(&added)));
    }
    if !gone.is_empty() {
        out.push(format!(
            "{}: keywords paused by the import {}",
            g.name,
            list(gone)
        ));
    }
    out.extend(negatives(&g.name, &o.negatives, &g.negatives));
    if let OldAd::Held { full } = old_ad {
        out.push(held_line(&g.name, full));
        return out;
    }
    out.extend(url_move(&g.name, &o.final_url, &g.final_url));
    out.extend(text_diff(
        &g.name,
        "headlines",
        &o.rsa.headlines,
        &g.rsa.headlines,
    ));
    out.extend(text_diff(
        &g.name,
        "descriptions",
        &o.rsa.descriptions,
        &g.rsa.descriptions,
    ));
    out.extend(pin_diff(
        &g.name,
        "headline",
        &o.rsa.headline_pins,
        &g.rsa.headline_pins,
    ));
    out.extend(pin_diff(
        &g.name,
        "description",
        &o.rsa.description_pins,
        &g.rsa.description_pins,
    ));
    match old_ad {
        OldAd::Paused => out.push(old_ad_paused(&g.name)),
        OldAd::Tested => out.push(format!(
            "{}: the new ad runs next to the old one for {AD_TEST_DAYS} days, both enabled. When the test should end, compare them in Google Ads and pause the weaker one by hand",
            g.name
        )),
        OldAd::Kept | OldAd::Held { .. } | OldAd::AppKept | OldAd::AppEdited => {}
    }
    out
}

/// Why the new ad is left out of the files: the group has no room for it, or the advertiser
/// wants a rewrite only for a finding. It speaks of the rewrite and the exported ad only: another
/// serving ad that a `TrailingAd` names still gets its own pause line.
fn held_line(group: &str, full: bool) -> String {
    let why = if full {
        format!("the group already serves {MAX_ENABLED_RSA} ads")
    } else {
        "guardrails.rewrite_only_on_findings is on".to_string()
    };
    format!(
        "{group}: the new ad is left out of the files because {why} and the ad this run exported has no finding: the import does not add the new ad or pause the exported one"
    )
}

/// A held App ad: it converts, so the import leaves it as it is. The new texts are not in the
/// files, and the Low ones are listed to swap by hand in Google Ads.
fn app_ad_kept(live: &Live, campaign: &str, group: &str) -> String {
    let low: Vec<String> = low_texts(live, campaign, group)
        .iter()
        .map(|t| format!("`{t}`"))
        .collect();
    format!(
        "{group}: the ad converts, so the import keeps it: no new ad and the old one is not paused. Swap the texts rated Low by hand in Google Ads: {}",
        list(&low)
    )
}

/// A held App ad that was changed in Google Ads since the base run: the base run's texts are not
/// the ones that serve, so a swap or a pause written from them could hit nothing.
fn app_ad_edited(group: &str) -> String {
    format!(
        "{group}: the ad changed in Google Ads since the last run, so the import leaves it alone: no new ad and the old one is not paused. The next run needs a fresh base run, or edit the ad by hand"
    )
}

/// The page a kept group moves to, when it is another page than the one the base run exported
/// (`page_key`, so a trailing slash is no move). A group that ran on another page in the live
/// account may show the base run URL as the old one.
fn url_move(name: &str, old: &str, new: &str) -> Option<String> {
    let moved = !old.trim().is_empty() && !new.trim().is_empty() && page_key(old) != page_key(new);
    moved.then(|| format!("{name}: final URL {old} to {new}"))
}

fn old_ad_paused(group: &str) -> String {
    format!("{group}: the old ad is paused by the import")
}

fn asset_texts(o: &AssetGroup, g: &AssetGroup) -> Vec<String> {
    [
        ("headlines", &o.headlines, &g.headlines),
        ("long headlines", &o.long_headlines, &g.long_headlines),
        ("descriptions", &o.descriptions, &g.descriptions),
    ]
    .into_iter()
    .filter_map(|(kind, old, new)| text_diff(&g.name, kind, old, new))
    .collect()
}

/// One line for a kind of text of an ad: how many stayed, which went and which came. None when
/// the same texts stay, in any order.
fn text_diff(scope: &str, kind: &str, old: &[String], new: &[String]) -> Option<String> {
    let has = |list: &[String], t: &String| list.iter().any(|x| same(x, t));
    let removed: Vec<String> = old
        .iter()
        .filter(|t| !has(new, t))
        .map(|t| format!("`{t}`"))
        .collect();
    let added: Vec<String> = new
        .iter()
        .filter(|t| !has(old, t))
        .map(|t| format!("`{t}`"))
        .collect();
    if removed.is_empty() && added.is_empty() {
        return None;
    }
    let kept = new.iter().filter(|t| has(old, t)).count();
    let mut line = format!("{scope}: {kind} kept {kept}");
    if !removed.is_empty() {
        let _ = write!(line, ", removed {}", list(&removed));
    }
    if !added.is_empty() {
        let _ = write!(line, ", new {}", list(&added));
    }
    Some(line)
}

/// The pins of an ad when they changed, as `text` at position.
fn pin_diff(scope: &str, kind: &str, old: &[Pin], new: &[Pin]) -> Option<String> {
    let key = |p: &Pin| (normalize(&p.text), p.position);
    let (a, b): (Vec<_>, Vec<_>) = (old.iter().map(key).collect(), new.iter().map(key).collect());
    if a.iter().all(|k| b.contains(k)) && b.iter().all(|k| a.contains(k)) {
        return None;
    }
    let pins: Vec<String> = new
        .iter()
        .map(|p| format!("`{}` at {}", p.text, p.position))
        .collect();
    Some(if pins.is_empty() {
        format!("{scope}: {kind} pins removed")
    } else {
        format!("{scope}: {kind} pins {}", list(&pins))
    })
}

fn negatives(scope: &str, old: &[Keyword], new: &[Keyword]) -> Vec<String> {
    let (added, gone) = diff(old, new);
    let mut out = Vec::new();
    if !added.is_empty() {
        out.push(format!("{scope}: negatives added {}", list(&added)));
    }
    if !gone.is_empty() {
        out.push(format!(
            "{scope}: negatives dropped, remove them by hand in Google Ads (an import does not delete) {}",
            list(&gone)
        ));
    }
    out
}

/// Keywords in `new` and not in `old`, and the other way round, as `text (match)`.
fn diff(old: &[Keyword], new: &[Keyword]) -> (Vec<String>, Vec<String>) {
    let missing = |from: &[Keyword], to: &[Keyword]| -> Vec<String> {
        from.iter()
            .filter(|k| {
                !to.iter()
                    .any(|t| t.match_type == k.match_type && same(&t.text, &k.text))
            })
            .map(|k| format!("`{}` ({:?})", k.text, k.match_type).to_lowercase())
            .collect()
    };
    (missing(new, old), missing(old, new))
}

fn list(items: &[String]) -> String {
    let shown: Vec<&str> = items.iter().take(LISTED).map(String::as_str).collect();
    let more = items.len().saturating_sub(LISTED);
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        google::{BidStrategy, Cents, Intent, MatchType, Rsa},
        perf::{
            AdGroupPerf, CampaignPerf, KeywordPerf, Performance, ReportFile, ReportKind,
            ReportedMatch, Window,
        },
    };

    fn kw(t: &str, m: MatchType) -> Keyword {
        Keyword {
            text: t.into(),
            match_type: m,
        }
    }

    fn campaign(name: &str, budget: u64, groups: Vec<AdGroup>) -> Campaign {
        Campaign {
            app_store: None,
            kind: Default::default(),
            asset_groups: Vec::new(),
            name: name.into(),
            slug: crate::input::slugify(name),
            intent: Intent::Generic,
            daily_budget: Cents(budget),
            bid_strategy: BidStrategy::ManualCpc,
            rationale: String::new(),
            planned_ad_groups: Vec::new(),
            ad_groups: groups,
            negatives: Vec::new(),
            assets: None,
        }
    }

    fn group(name: &str, cpc: u64, keywords: Vec<Keyword>) -> AdGroup {
        AdGroup {
            main_keyword: String::new(),
            name: name.into(),
            default_cpc: Cents(cpc),
            cpc_rationale: String::new(),
            final_url: String::new(),
            keywords,
            negatives: Vec::new(),
            rsa: Rsa::default(),
        }
    }

    fn fixture() -> (Live, Account) {
        let old = Account {
            brand_kit: None,
            campaigns: vec![
                campaign(
                    "Catalogo",
                    7000,
                    vec![
                        group("tintos", 120, vec![kw("malbec", MatchType::Phrase)]),
                        group("brancos", 120, vec![]),
                    ],
                ),
                campaign("Marca", 2500, vec![group("marca", 60, vec![])]),
                campaign("Antiga", 1000, vec![]),
            ],
        };
        let mut tintos = group("tintos", 120, vec![kw("malbec", MatchType::Exact)]);
        tintos.rsa.headlines = vec!["Novo".into()];
        let mut catalogo = campaign("Catalogo", 5000, vec![tintos]);
        catalogo.negatives = vec![kw("preço", MatchType::Phrase)];
        let new = Account {
            brand_kit: None,
            campaigns: vec![
                catalogo,
                campaign("Marca", 2500, vec![group("marca", 110, vec![])]),
                campaign("Nova", 1000, vec![]),
            ],
        };
        let performance = Performance {
            window: Some(Window {
                start: "2026-10-03".into(),
                end: "2026-10-05".into(),
                days: 3,
            }),
            reports: vec![ReportFile {
                file: "termos.csv".into(),
                kind: ReportKind::SearchTerms,
                rows: 1706,
                window: None,
            }],
            unknown_files: vec!["notas.csv: no known report header".into()],
            ignored_campaigns: vec!["Rotulos antigo".into()],
            campaigns: vec![CampaignPerf {
                name: "Catalogo".into(),
                thin: true,
                ..Default::default()
            }],
            mixed_windows: false,
            ..Default::default()
        };
        (
            Live {
                baseline: old,
                performance,
            },
            new,
        )
    }

    fn asset_group(name: &str, headlines: &[&str]) -> crate::google::AssetGroup {
        crate::google::AssetGroup {
            name: name.into(),
            final_url: String::new(),
            business_name: String::new(),
            headlines: headlines.iter().map(|h| h.to_string()).collect(),
            long_headlines: vec![],
            descriptions: vec![],
            search_themes: vec![],
            images: vec![],
        }
    }

    #[test]
    fn changes_cover_asset_groups_and_campaigns_paused_in_google_ads() {
        let (mut live, mut new) = fixture();
        let mut old_feed = campaign("Feed", 1000, vec![]);
        old_feed.asset_groups = vec![
            asset_group("tintos", &["A"]),
            asset_group("brancos", &["B"]),
        ];
        live.baseline.campaigns.push(old_feed);
        let mut feed = campaign("Feed", 1000, vec![]);
        feed.asset_groups = vec![asset_group("tintos", &["A2"]), asset_group("rose", &["C"])];
        new.campaigns.push(feed);
        live.performance.campaigns.push(CampaignPerf {
            name: "Marca".into(),
            live_status: Some(crate::perf::LiveStatus::Paused),
            ..Default::default()
        });
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        for needle in [
            "new asset group rose",
            "asset group brancos dropped, paused by the import",
            "tintos: headlines kept 0, removed `A`, new `A2`",
            "**Marca** is paused in Google Ads and comes enabled",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    fn live_enabled(live: &mut Live, name: &str) {
        live.performance.campaigns.push(CampaignPerf {
            name: name.into(),
            live_status: Some(crate::perf::LiveStatus::Enabled),
            ..Default::default()
        });
    }

    fn kit() -> crate::google::BrandKit {
        crate::google::BrandKit {
            headlines: vec![],
            descriptions: vec![],
            differentiators: vec![],
        }
    }

    /// A live account with one Search group "tintos" whose ad changes from `Keep` and `Old low`
    /// to `keep` and `Fresh`, and the new account.
    fn replaced_ad_fixture() -> (Live, Account) {
        let mut old = group("tintos", 120, vec![]);
        old.rsa.headlines = vec!["Keep".into(), "Old low".into()];
        old.rsa.descriptions = vec!["Same description".into()];
        let mut new = group("tintos", 120, vec![]);
        new.rsa.headlines = vec!["keep".into(), "Fresh".into()];
        new.rsa.descriptions = vec!["Same description".into()];
        new.rsa.headline_pins = vec![crate::google::Pin {
            text: "Keep".into(),
            position: 1,
        }];
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![campaign("Catalogo", 7000, vec![old])];
        live.baseline.brand_kit = Some(kit());
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Catalogo");
        acc.brand_kit = Some(kit());
        acc.campaigns = vec![campaign("Catalogo", 7000, vec![new])];
        (live, acc)
    }

    #[test]
    fn ad_pins_list_every_written_ad_and_changes_keeps_the_diff() {
        let (live, mut acc) = replaced_ad_fixture();
        let mut kept = group("brancos", 90, vec![]);
        kept.rsa.description_pins = vec![crate::google::Pin {
            text: "Same description".into(),
            position: 2,
        }];
        acc.campaigns[0].ad_groups.push(kept);
        let mut md = String::new();
        crate::report::ad_pins_section(&mut md, &acc, &[]);
        assert!(md.contains("- tintos: headline \"Keep\" at 1"), "{md}");
        assert!(
            md.contains("- brancos: description \"Same description\" at 2"),
            "{md}"
        );
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(md.contains("tintos: headline pins `Keep` at 1"), "{md}");
    }

    #[test]
    fn a_replaced_ad_lists_each_text_and_says_the_new_ad_runs_next_to_the_old_one() {
        let (live, acc) = replaced_ad_fixture();
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        for needle in [
            "tintos: headlines kept 1, removed `Old low`, new `Fresh`",
            "tintos: headline pins `Keep` at 1",
            &format!(
                "tintos: the new ad runs next to the old one for {AD_TEST_DAYS} days, both enabled"
            ),
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
        assert!(!md.contains("descriptions kept"), "unchanged kind: {md}");
        assert!(md.contains("pause the weaker one by hand"), "{md}");
        assert!(!md.contains("pause the old ad"), "{md}");
        assert!(!md.contains("old ad is paused"), "{md}");
    }

    #[test]
    fn a_replaced_ad_with_a_low_text_that_ran_says_the_old_ad_is_paused() {
        let (mut live, acc) = replaced_ad_fixture();
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            assets: vec![crate::perf::AssetPerf {
                text: "Old low".into(),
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
            }],
            ..Default::default()
        }];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(
            md.contains("tintos: the old ad is paused by the import"),
            "{md}"
        );
        assert!(!md.contains("runs next to the old one"), "{md}");
    }

    /// An ad of the report whose texts are the old ad of `replaced_ad_fixture` or `headlines`.
    fn serving_ad(
        id: &str,
        headlines: &[&str],
        status: crate::perf::LiveStatus,
    ) -> crate::perf::AdPerf {
        let text = |t: &str| crate::perf::AdText {
            text: t.into(),
            pin: None,
        };
        crate::perf::AdPerf {
            id: id.into(),
            status: Some(status),
            headlines: headlines.iter().map(|t| text(t)).collect(),
            descriptions: vec![text("Same description")],
            ..Default::default()
        }
    }

    fn with_report_ads(live: &mut Live, ads: Vec<crate::perf::AdPerf>) {
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            ads,
            ..Default::default()
        }];
    }

    #[test]
    fn a_replaced_ad_the_report_shows_paused_is_not_reported_as_a_test() {
        use crate::perf::LiveStatus::Paused;
        let (mut live, acc) = replaced_ad_fixture();
        with_report_ads(
            &mut live,
            vec![serving_ad("1", &["Keep", "Old low"], Paused)],
        );
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(!md.contains("runs next to the old one"), "{md}");
        assert!(!md.contains("pause the weaker one by hand"), "{md}");
    }

    #[test]
    fn a_trailing_live_ad_is_named_and_the_rewrite_runs_as_a_test() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) = replaced_ad_fixture();
        let mut best = serving_ad("1", &["Keep", "Old low"], Enabled);
        (best.metrics.impressions, best.metrics.clicks) = (1_000, 100);
        let mut worse = serving_ad("2", &["Outro anuncio"], Enabled);
        (worse.metrics.impressions, worse.metrics.clicks) = (2_500, 100);
        with_report_ads(&mut live, vec![best, worse]);
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(
            md.contains("tintos: the live ad `Outro anuncio` is paused by the import"),
            "{md}"
        );
        assert!(md.contains("runs next to the old one"), "{md}");
        assert!(!md.contains("old ad is paused"), "{md}");
    }

    #[test]
    fn a_group_serving_two_ads_with_no_finding_runs_the_test_and_pauses_nothing() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) = replaced_ad_fixture();
        with_report_ads(
            &mut live,
            vec![
                serving_ad("1", &["Keep", "Old low"], Enabled),
                serving_ad("2", &["Outro anuncio"], Enabled),
            ],
        );
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(md.contains("runs next to the old one"), "{md}");
        assert!(!md.contains("old ad is paused"), "{md}");
        assert!(!md.contains("the live ad"), "{md}");
    }

    #[test]
    fn a_rewrite_held_back_in_a_group_serving_three_ads_says_so_in_one_line() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) = replaced_ad_fixture();
        with_report_ads(
            &mut live,
            vec![
                serving_ad("1", &["Keep", "Old low"], Enabled),
                serving_ad("2", &["Dois"], Enabled),
                serving_ad("3", &["Tres"], Enabled),
            ],
        );
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        let held = format!(
            "tintos: the new ad is left out of the files because the group already serves {MAX_ENABLED_RSA} ads and the ad this run exported has no finding: the import does not add the new ad or pause the exported one"
        );
        assert_eq!(md.matches(&held).count(), 1, "{md}");
        for gone in [
            "old ad is paused",
            "the live ad",
            "runs next to",
            "headlines kept",
            "pins",
        ] {
            assert!(!md.contains(gone), "{gone} in\n{md}");
        }
    }

    #[test]
    fn a_rewrite_held_by_rewrite_only_on_findings_says_the_key() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) = replaced_ad_fixture();
        with_report_ads(
            &mut live,
            vec![
                serving_ad("1", &["Keep", "Old low"], Enabled),
                serving_ad("2", &["Dois"], Enabled),
            ],
        );
        let mut off = String::new();
        changes(&mut off, &live, &acc, false, &Guardrails::default());
        assert!(off.contains("runs next to the old one"), "{off}");
        assert!(!off.contains("rewrite_only_on_findings"), "{off}");

        let guard = Guardrails {
            rewrite_only_on_findings: true,
            ..Guardrails::default()
        };
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &guard);
        let held = "tintos: the new ad is left out of the files because guardrails.rewrite_only_on_findings is on and the ad this run exported has no finding: the import does not add the new ad or pause the exported one";
        assert_eq!(md.matches(held).count(), 1, "{md}");
        for gone in [
            "old ad is paused",
            "the live ad",
            "runs next to",
            "already serves",
            "headlines kept",
            "pins",
        ] {
            assert!(!md.contains(gone), "{gone} in\n{md}");
        }
    }

    #[test]
    fn a_held_rewrite_does_not_hide_the_pause_of_a_trailing_live_ad() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) = replaced_ad_fixture();
        let mut best = serving_ad("1", &["Keep", "Old low"], Enabled);
        (best.metrics.impressions, best.metrics.clicks) = (1_000, 100);
        let mut worse = serving_ad("2", &["Outro anuncio"], Enabled);
        (worse.metrics.impressions, worse.metrics.clicks) = (2_500, 100);
        with_report_ads(&mut live, vec![best, worse]);
        let guard = Guardrails {
            rewrite_only_on_findings: true,
            ..Guardrails::default()
        };
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &guard);
        let held = "tintos: the new ad is left out of the files because guardrails.rewrite_only_on_findings is on and the ad this run exported has no finding";
        assert_eq!(md.matches(held).count(), 1, "{md}");
        assert!(
            md.contains("tintos: the live ad `Outro anuncio` is paused by the import"),
            "{md}"
        );
        for gone in [
            "nothing has a finding",
            "no ad is added or paused",
            "nothing is paused",
            "runs next to",
        ] {
            assert!(!md.contains(gone), "{gone} in\n{md}");
        }
    }

    #[test]
    fn a_group_with_no_ad_before_has_no_old_ad_to_pause() {
        let old = group("tintos", 120, vec![]);
        let mut new = group("tintos", 120, vec![]);
        new.rsa.headlines = vec!["Novo".into()];
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![campaign("Catalogo", 7000, vec![old])];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Catalogo");
        acc.brand_kit = Some(kit());
        acc.campaigns = vec![campaign("Catalogo", 7000, vec![new])];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(md.contains("tintos: headlines kept 0, new `Novo`"), "{md}");
        assert!(!md.contains("old ad is paused"), "{md}");
        assert!(!md.contains("runs next to the old one"), "{md}");
    }

    #[test]
    fn an_app_ad_replaced_in_place_says_the_old_ad_is_paused() {
        let mut old = campaign("App", 1000, vec![]);
        old.kind = crate::google::CampaignKind::AppInstalls;
        old.asset_groups = vec![asset_group("loja", &["A", "B"])];
        let mut new = campaign("App", 1000, vec![]);
        new.kind = crate::google::CampaignKind::AppInstalls;
        new.asset_groups = vec![asset_group("loja", &["A", "C"])];
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![old];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "App");
        acc.campaigns = vec![new];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        for needle in [
            "loja: headlines kept 1, removed `B`, new `C`",
            "loja: the old ad is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    /// `replaced_ad_fixture` with the group "tintos" on `old` before and `new` now.
    fn moved_search_group(old: &str, new: &str) -> (Live, Account) {
        let (mut live, mut acc) = replaced_ad_fixture();
        live.baseline.campaigns[0].ad_groups[0].final_url = old.into();
        acc.campaigns[0].ad_groups[0].final_url = new.into();
        (live, acc)
    }

    fn changes_md(live: &Live, acc: &Account) -> String {
        let mut md = String::new();
        changes(&mut md, live, acc, false, &Guardrails::default());
        md
    }

    #[test]
    fn a_search_group_moved_to_another_page_says_from_where_to_where() {
        let (live, acc) =
            moved_search_group("https://example.com/plans", "https://example.com/app");
        let md = changes_md(&live, &acc);
        let line = "tintos: final URL https://example.com/plans to https://example.com/app";
        assert_eq!(md.matches(line).count(), 1, "{md}");
    }

    #[test]
    fn a_trailing_slash_is_not_a_move() {
        let (live, acc) =
            moved_search_group("https://example.com/plans", "https://EXAMPLE.com/plans/");
        let md = changes_md(&live, &acc);
        assert!(!md.contains("final URL"), "{md}");
    }

    #[test]
    fn a_group_with_no_url_before_or_now_claims_no_move() {
        let (live, acc) = moved_search_group("", "https://example.com/app");
        assert!(!changes_md(&live, &acc).contains("final URL"));
        let (live, acc) = moved_search_group("https://example.com/plans", "");
        assert!(!changes_md(&live, &acc).contains("final URL"));
    }

    #[test]
    fn a_held_rewrite_claims_no_move() {
        use crate::perf::LiveStatus::Enabled;
        let (mut live, acc) =
            moved_search_group("https://example.com/plans", "https://example.com/app");
        with_report_ads(
            &mut live,
            vec![
                serving_ad("1", &["Keep", "Old low"], Enabled),
                serving_ad("2", &["Dois"], Enabled),
                serving_ad("3", &["Tres"], Enabled),
            ],
        );
        let md = changes_md(&live, &acc);
        assert!(md.contains("the new ad is left out of the files"), "{md}");
        assert!(!md.contains("final URL"), "{md}");
    }

    fn feed(kind: crate::google::CampaignKind, url: &str) -> Campaign {
        let mut c = campaign("Feed", 1000, vec![]);
        c.kind = kind;
        let mut g = asset_group("loja", &["A", "B"]);
        g.final_url = url.into();
        c.asset_groups = vec![g];
        c
    }

    fn feed_report(kind: crate::google::CampaignKind, old: &str, new: &str) -> String {
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![feed(kind, old)];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Feed");
        acc.campaigns = vec![feed(kind, new)];
        changes_md(&live, &acc)
    }

    #[test]
    fn a_demand_gen_group_moved_to_another_page_says_so_and_that_the_old_ad_is_paused() {
        let md = feed_report(
            crate::google::CampaignKind::DemandGen,
            "https://example.com/",
            "https://example.com/app",
        );
        for needle in [
            "loja: final URL https://example.com/ to https://example.com/app",
            "loja: the old ad is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
        let same = feed_report(
            crate::google::CampaignKind::DemandGen,
            "https://example.com/app",
            "https://example.com/app/",
        );
        assert!(!same.contains("final URL"), "{same}");
    }

    fn dg_ad(id: &str, ad_type: &str, status: LiveStatus) -> crate::perf::AdPerf {
        crate::perf::AdPerf {
            id: id.into(),
            ad_type: ad_type.into(),
            status: Some(status),
            final_url: "https://example.com/app".into(),
            ..Default::default()
        }
    }

    /// A Demand Gen group "loja" on one page with the ads of the report.
    fn dg_with_ads(kind: crate::google::CampaignKind, ads: Vec<crate::perf::AdPerf>) -> String {
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![feed(kind, "https://example.com/app")];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Feed");
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "loja".into(),
            ads,
            ..Default::default()
        }];
        acc.campaigns = vec![feed(kind, "https://example.com/app")];
        changes_md(&live, &acc)
    }

    fn feed_with_ads(ads: Vec<crate::perf::AdPerf>) -> String {
        let kind = crate::google::CampaignKind::DemandGen;
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![feed(kind, "https://example.com/")];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Feed");
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "loja".into(),
            ads,
            ..Default::default()
        }];
        acc.campaigns = vec![feed(kind, "https://example.com/app")];
        changes_md(&live, &acc)
    }

    #[test]
    fn a_replaced_demand_gen_group_keeps_its_video_ad_on() {
        use crate::perf::LiveStatus::Enabled;
        let md = feed_with_ads(vec![
            dg_ad("101", "Demand Gen image ad", Enabled),
            dg_ad("102", "Demand Gen video ad", Enabled),
        ]);
        let paused = "loja: the live Demand Gen image ad on https://example.com/app (ad id 101) is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts";
        let stays = "loja: the live Demand Gen video ad on https://example.com/app (ad id 102) stays on, because the Editor file cannot write that ad type";
        assert!(md.contains(paused), "{md}");
        assert!(md.contains(stays), "{md}");
        assert!(!md.contains("(ad id 102) is paused"), "{md}");
        assert_eq!(md.matches("Demand Gen video ad 102").count(), 1, "{md}");
        assert!(!md.contains("by its content"), "{md}");
    }

    #[test]
    fn a_replaced_demand_gen_group_keeps_its_carousel_ad_on() {
        use crate::perf::LiveStatus::Enabled;
        let md = feed_with_ads(vec![
            dg_ad("101", "Demand Gen image ad", Enabled),
            dg_ad("103", "Demand Gen carousel ad", Enabled),
        ]);
        let stays = "loja: the live Demand Gen carousel ad on https://example.com/app (ad id 103) stays on, because the Editor file cannot write that ad type";
        assert!(md.contains(stays), "{md}");
        assert!(!md.contains("(ad id 103) is paused"), "{md}");
    }

    #[test]
    fn a_replaced_demand_gen_group_with_only_a_carousel_ad_says_it_stays_on() {
        use crate::perf::LiveStatus::Enabled;
        let md = feed_with_ads(vec![dg_ad("103", "Demand Gen carousel ad", Enabled)]);
        let stays = "loja: the live Demand Gen carousel ad on https://example.com/app (ad id 103) stays on, because the Editor file cannot write that ad type";
        assert!(md.contains(stays), "{md}");
        assert!(!md.contains("is paused by the import"), "{md}");
        assert!(!md.contains("names the ad of the last run"), "{md}");
    }

    #[test]
    fn a_replaced_app_group_still_pauses_its_video_ad() {
        use crate::{google::CampaignKind::AppInstalls, perf::LiveStatus::Enabled};
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![feed(AppInstalls, "https://example.com/app")];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Feed");
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "loja".into(),
            ads: vec![dg_ad("102", "App video ad", Enabled)],
            ..Default::default()
        }];
        let mut new = feed(AppInstalls, "https://example.com/app");
        new.asset_groups[0] = asset_group("loja", &["A", "C"]);
        new.asset_groups[0].final_url = "https://example.com/app".into();
        acc.campaigns = vec![new];
        let md = changes_md(&live, &acc);
        assert!(md.contains("(ad id 102) is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts"), "{md}");
        assert!(!md.contains("stays on, because"), "{md}");
    }

    #[test]
    fn a_replaced_group_with_no_reported_ad_names_the_ad_of_the_last_run() {
        let md = feed_with_ads(vec![]);
        assert!(
            md.contains("The Ads report lists no ad for this group"),
            "{md}"
        );
    }

    #[test]
    fn an_enabled_demand_gen_video_ad_is_named_with_its_page_and_what_to_do() {
        use crate::{google::CampaignKind::DemandGen, perf::LiveStatus::Enabled};
        let md = dg_with_ads(
            DemandGen,
            vec![
                dg_ad("101", "Demand Gen image ad", Enabled),
                dg_ad("102", "Demand Gen video ad", Enabled),
            ],
        );
        let line = "loja: the Ads report lists an enabled Demand Gen video ad 102 on https://example.com/app. The Editor file writes no new enabled `Demand Gen video ad` row";
        assert_eq!(md.matches(line).count(), 1, "{md}");
        assert!(md.contains("It is already on the planned page"), "{md}");
        assert!(md.contains("pause it by hand in Google Ads"), "{md}");
        assert!(!md.contains("101"), "{md}");
    }

    #[test]
    fn a_reported_demand_gen_video_ad_warns_when_the_plan_keeps_the_ad() {
        use crate::{google::CampaignKind::DemandGen, perf::LiveStatus::Enabled};
        let md = dg_with_ads(
            DemandGen,
            vec![
                dg_ad("101", "Demand Gen image ad", Enabled),
                dg_ad("102", "Demand Gen video ad", Enabled),
            ],
        );
        assert!(
            md.contains("Demand Gen video ads left out of the files:"),
            "{md}"
        );
        let line = "loja: the Ads report lists an enabled Demand Gen video ad 102 on https://example.com/app. The Editor file writes no new enabled `Demand Gen video ad` row, and this live video ad has no `Paused` row either, so it keeps serving as it is.";
        assert_eq!(md.matches(line).count(), 1, "{md}");
        assert!(!md.contains("is paused by the import"), "{md}");
    }

    #[test]
    fn a_demand_gen_video_ad_of_a_replaced_group_is_still_left_out_of_the_files() {
        use crate::perf::LiveStatus::Enabled;
        let md = feed_with_ads(vec![
            dg_ad("101", "Demand Gen image ad", Enabled),
            dg_ad("102", "Demand Gen video ad", Enabled),
        ]);
        let line = "loja: the live Demand Gen video ad on https://example.com/app (ad id 102) is paused by the import";
        assert!(!md.contains(line), "{md}");
        assert!(
            md.contains("Demand Gen video ads left out of the files:"),
            "{md}"
        );
        assert!(md.contains("keeps serving as it is"), "{md}");
    }

    #[test]
    fn a_portuguese_video_ad_type_also_warns() {
        use crate::{google::CampaignKind::DemandGen, perf::LiveStatus::Enabled};
        let md = dg_with_ads(
            DemandGen,
            vec![dg_ad(
                "102",
                "Anúncio em vídeo da Geração de demanda",
                Enabled,
            )],
        );
        assert!(md.contains("Demand Gen video ad 102"), "{md}");
    }

    #[test]
    fn paused_video_ads_image_ads_and_other_campaigns_give_no_video_warning() {
        use crate::{
            google::CampaignKind::{DemandGen, Search},
            perf::LiveStatus::{Enabled, Paused, Removed},
        };
        let video = "Demand Gen video ad";
        for ads in [
            vec![dg_ad("102", video, Paused)],
            vec![dg_ad("102", video, Removed)],
            vec![dg_ad("101", "Demand Gen image ad", Enabled)],
        ] {
            let md = dg_with_ads(DemandGen, ads);
            assert!(!md.contains("video ad"), "{md}");
        }
        let md = dg_with_ads(Search, vec![dg_ad("102", video, Enabled)]);
        assert!(!md.contains("video ad"), "{md}");
    }

    #[test]
    fn a_video_ad_with_no_url_in_the_report_says_so() {
        use crate::{google::CampaignKind::DemandGen, perf::LiveStatus::Enabled};
        let mut ad = dg_ad("102", "Demand Gen video ad", Enabled);
        ad.final_url.clear();
        let md = dg_with_ads(DemandGen, vec![ad]);
        assert!(md.contains("with no final URL in the report"), "{md}");
    }

    #[test]
    fn a_paused_live_demand_gen_ad_is_listed_by_type_page_and_id() {
        let mut image = serving_ad("1001", &["Live"], crate::perf::LiveStatus::Enabled);
        image.ad_type = "Demand Gen image ad".into();
        image.final_url = "https://example.com/comunidade".into();
        let md = feed_with_ads(vec![image]);
        let line = "loja: the live Demand Gen image ad on https://example.com/comunidade (ad id 1001) is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts";
        assert!(md.contains(line), "{md}");
        assert!(!md.contains("no ad for this group"), "{md}");
        assert!(!md.contains("Its live ads are unknown"), "{md}");
    }

    #[test]
    fn a_demand_gen_pause_with_no_live_ad_says_it_falls_back_to_the_last_run() {
        let md = feed_report(
            crate::google::CampaignKind::DemandGen,
            "https://example.com/",
            "https://example.com/app",
        );
        let line = "The Ads report lists no ad for this group, so the Paused row names the ad of the last run (https://example.com/)";
        assert!(md.contains(line), "{md}");
        assert!(
            md.contains("**Feed**: the reports show this campaign, but the Ads report lists no ad for it. Its live ads are unknown"),
            "{md}"
        );
    }

    #[test]
    fn an_app_group_links_to_the_store_so_its_url_is_not_a_move() {
        let md = feed_report(
            crate::google::CampaignKind::AppInstalls,
            "https://play.google.com/store/apps/details?id=a",
            "https://play.google.com/store/apps/details?id=b",
        );
        assert!(!md.contains("final URL"), "{md}");
    }

    #[test]
    fn a_converting_app_ad_with_low_texts_is_kept_and_lists_them_to_swap_by_hand() {
        let mut old = campaign("App", 1000, vec![]);
        old.kind = crate::google::CampaignKind::AppInstalls;
        old.asset_groups = vec![asset_group("loja", &["A", "B"])];
        let mut new = campaign("App", 1000, vec![]);
        new.kind = crate::google::CampaignKind::AppInstalls;
        new.asset_groups = vec![asset_group("loja", &["A", "C"])];
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![old];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "App");
        live.performance.campaigns[0].ad_groups = vec![crate::perf::AdGroupPerf {
            name: "loja".into(),
            metrics: Some(crate::perf::Metrics {
                conversions: 6596.0,
                ..Default::default()
            }),
            assets: vec![crate::perf::AssetPerf {
                text: "B".into(),
                kind: "Headline".into(),
                label: crate::perf::AssetLabel::Low,
                label_text: String::new(),
                impressions: 500,
                clicks: 0,
                cost: crate::money::Cents(0),
                conversions: 0.0,
                ctr_pct: None,
                pinned: None,
                status: None,
            }],
            ..Default::default()
        }];
        acc.campaigns = vec![new];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        let kept = "loja: the ad converts, so the import keeps it: no new ad and the old one is not paused. Swap the texts rated Low by hand in Google Ads: `B`";
        assert_eq!(md.matches(kept).count(), 1, "{md}");
        assert!(!md.contains("the old ad is paused"), "{md}");
        assert!(!md.contains("headlines kept"), "{md}");
    }

    #[test]
    fn a_converting_app_ad_sent_back_unchanged_still_lists_the_low_texts_to_swap() {
        let mut old = campaign("App", 1000, vec![]);
        old.kind = crate::google::CampaignKind::AppInstalls;
        old.asset_groups = vec![asset_group("loja", &["A", "B"])];
        let new = old.clone();
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![old];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "App");
        let low = |conversions| crate::perf::AdGroupPerf {
            name: "loja".into(),
            metrics: Some(crate::perf::Metrics {
                conversions,
                ..Default::default()
            }),
            assets: vec![crate::perf::AssetPerf {
                text: "B".into(),
                kind: "Headline".into(),
                label: crate::perf::AssetLabel::Low,
                label_text: String::new(),
                impressions: 500,
                clicks: 0,
                cost: crate::money::Cents(0),
                conversions: 0.0,
                ctr_pct: None,
                pinned: None,
                status: None,
            }],
            ..Default::default()
        };
        live.performance.campaigns[0].ad_groups = vec![low(6596.0)];
        acc.campaigns = vec![new];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        let kept = "loja: the ad converts, so the import keeps it: no new ad and the old one is not paused. Swap the texts rated Low by hand in Google Ads: `B`";
        assert_eq!(md.matches(kept).count(), 1, "{md}");
        // Not eligible: the same unchanged group says nothing.
        live.performance.campaigns[0].ad_groups = vec![low(1.0)];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        assert!(!md.contains("Swap the texts rated Low"), "{md}");
    }

    #[test]
    fn an_app_ad_swapped_in_google_ads_says_it_changed_and_needs_a_fresh_base_run() {
        let mut old = campaign("App", 1000, vec![]);
        old.kind = crate::google::CampaignKind::AppInstalls;
        old.asset_groups = vec![asset_group("loja", &["A", "B"])];
        let mut new = campaign("App", 1000, vec![]);
        new.kind = crate::google::CampaignKind::AppInstalls;
        new.asset_groups = vec![asset_group("loja", &["A", "C"])];
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![old];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "App");
        let shown = |text: &str, status| crate::perf::AssetPerf {
            text: text.into(),
            kind: "Headline".into(),
            label: crate::perf::AssetLabel::Learning,
            label_text: String::new(),
            impressions: 10,
            clicks: 0,
            cost: crate::money::Cents(0),
            conversions: 0.0,
            ctr_pct: None,
            pinned: None,
            status,
        };
        live.performance.campaigns[0].ad_groups = vec![crate::perf::AdGroupPerf {
            name: "loja".into(),
            metrics: Some(crate::perf::Metrics {
                conversions: 6596.0,
                ..Default::default()
            }),
            assets: vec![
                shown("A", None),
                shown("B", Some(LiveStatus::Paused)),
                shown("Trocado a mao", Some(LiveStatus::Enabled)),
            ],
            ..Default::default()
        }];
        acc.campaigns = vec![new];
        let mut md = String::new();
        changes(&mut md, &live, &acc, false, &Guardrails::default());
        let edited = "loja: the ad changed in Google Ads since the last run, so the import leaves it alone: no new ad and the old one is not paused. The next run needs a fresh base run, or edit the ad by hand";
        assert_eq!(md.matches(edited).count(), 1, "{md}");
        assert!(!md.contains("the old ad is paused"), "{md}");
        assert!(!md.contains("Swap the texts rated Low"), "{md}");
    }

    #[test]
    fn changes_name_a_strategy_changed_by_hand_and_groups_of_older_imports() {
        let (mut live, new) = fixture();
        live.performance.campaigns[0].bid_strategy = "Maximizar as conversões".into();
        live.performance.campaigns[0].ad_groups = vec![crate::perf::AdGroupPerf {
            name: "Uvas antigas".into(),
            live_status: Some(LiveStatus::Enabled),
            ..Default::default()
        }];
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        for needle in [
            "bids with `Maximizar as conversões` in Google Ads, not Manual CPC",
            "ad group Uvas antigas serves in Google Ads and is not part of this run: paused by the import",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn performance_section_names_the_data_and_its_limits() {
        let (live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "2026-10-03 to 2026-10-05 (3 days)",
            "`termos.csv`: SearchTerms, 1706 rows",
            "skipped `notas.csv",
            "Rotulos antigo",
            "only their structure changed: Catalogo",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn the_business_file_section_shows_only_with_the_flag() {
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("Business file"), "{md}");
        live.performance.business_file = Some("new/business.toml".into());
        live.performance.business_changes = vec!["goal: sales to leads".into()];
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "## Business file",
            "came from `new/business.toml`",
            "- goal: sales to leads",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
        live.performance.business_changes.clear();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(md.contains("No top level key changed"), "{md}");
    }

    #[test]
    fn app_events_are_in_the_performance_section_only_when_there_are_some() {
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("app events"), "{md}");
        live.performance.app_events_file = Some("events.csv".into());
        live.performance.campaigns[0].app = Some(crate::perf::AppPerf::new(
            crate::input::AppStore::GooglePlay,
            crate::perf::StoreEvents {
                installs: 2000.0,
                in_app_actions: 100.0,
            },
            300.0,
            2400.0,
        ));
        live.performance.app_events_missing = vec!["Outro App".into()];
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "`events.csv`: app events from the product analytics",
            "app events of Catalogo: 2000 installs seen by the app, 100 in-app actions",
            "3.00 per in-app action",
            "judged without them: Outro App",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn an_untracked_campaign_comes_with_what_to_do_about_it() {
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("conversion action"), "{md}");
        assert!(md.contains("and under 30 conversions"), "{md}");
        live.performance.campaigns[0].untracked = true;
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(
            md.contains("Check the conversion action of Catalogo"),
            "{md}"
        );
    }

    #[test]
    fn conversion_actions_and_networks_are_in_the_performance_section_when_read() {
        use crate::perf::{ConversionActionPerf, NO_ACTION_FOR_STORE, Network, NetworkPerf};
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("conversion actions of"), "{md}");
        assert!(!md.contains("networks of"), "{md}");

        let net = |network, cost, ctr| NetworkPerf {
            network,
            cost_share_pct: Some(cost),
            conversions_share_pct: None,
            ctr_pct: Some(ctr),
        };
        let c = &mut live.performance.campaigns[0];
        c.conversion_actions = vec![ConversionActionPerf {
            name: "App (Android) first open".into(),
            conversions: 12.0,
            ..Default::default()
        }];
        c.untracked = true;
        c.untracked_reason = Some(NO_ACTION_FOR_STORE.into());
        c.off_goal_actions = vec!["Purchase".into()];
        c.networks = vec![
            net(Network::Search, 40.0, 4.0),
            net(Network::Display, 60.0, 22.5),
        ];
        c.accidental_display_clicks = true;
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "conversion actions of Catalogo: App (Android) first open (12)",
            "untracked, no conversion action for this store",
            "Catalogo optimizes on conversions that are not the goal of this account (installs): Purchase",
            "networks of Catalogo: search 40% of cost, CTR 4%; display 60% of cost, CTR 22.5%",
            "Display CTR of Catalogo is 22.5%, above 15%",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn reports_of_different_dates_are_called_out() {
        let (mut live, _) = fixture();
        live.performance.mixed_windows = true;
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(md.contains("cover different dates"), "{md}");
    }

    #[test]
    fn changes_list_what_moved_and_what_to_do_by_hand() {
        let (live, new) = fixture();
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        for needle in [
            "daily budget 70.00 to 50.00",
            "tintos: keywords added `malbec` (exact)",
            "tintos: keywords paused by the import `malbec` (phrase)",
            "ad group brancos dropped",
            "campaign: negatives added `preço` (phrase)",
            "tintos: headlines kept 0, new `Novo`",
            "marca: CPC 0.60 to 1.10",
            "**Nova**: new campaign",
            "**Antiga**: dropped, paused",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn the_paused_keywords_follow_the_keywords_report_when_there_is_one() {
        let (mut live, new) = fixture();
        let listed = |text: &str, m: ReportedMatch| KeywordPerf {
            not_serving: false,
            text: text.into(),
            match_type: Some(m),
            live_status: Some(LiveStatus::Enabled),
            status_reasons: String::new(),
            signals: Vec::new(),
            max_cpc: None,
            quality_score: None,
            first_page_bid: None,
            top_of_page_bid: None,
            metrics: Default::default(),
        };
        live.performance.reports.push(ReportFile {
            file: "palavras.csv".into(),
            kind: ReportKind::Keywords,
            rows: 2,
            window: None,
        });
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "tintos".into(),
            keywords: vec![
                listed("rioja", ReportedMatch::Broad),
                listed("malbec", ReportedMatch::Exact),
            ],
            ..Default::default()
        }];
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        assert!(
            md.contains("tintos: keywords paused by the import `rioja` (broad)"),
            "{md}"
        );
        assert!(!md.contains("`malbec` (phrase)"), "{md}");
    }

    #[test]
    fn keywords_proposed_before_and_never_imported_are_named_in_the_report() {
        let (mut live, mut new) = fixture();
        let g = live.baseline.campaigns[0].ad_groups[0].clone();
        new.campaigns[0].ad_groups[0]
            .keywords
            .push(kw("malbec", MatchType::Phrase));
        live.performance.reports.push(ReportFile {
            file: "palavras.csv".into(),
            kind: ReportKind::Keywords,
            rows: 1,
            window: None,
        });
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: g.name.clone(),
            keywords: vec![KeywordPerf {
                text: "outro".into(),
                match_type: Some(ReportedMatch::Exact),
                live_status: Some(LiveStatus::Enabled),
                status_reasons: String::new(),
                signals: Vec::new(),
                max_cpc: None,
                quality_score: None,
                first_page_bid: None,
                top_of_page_bid: None,
                not_serving: false,
                metrics: Default::default(),
            }],
            ..Default::default()
        }];
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        assert!(
            md.contains(
                "tintos: 1 keywords left out, proposed before and never imported `malbec` (phrase)"
            ),
            "{md}"
        );
    }

    #[test]
    fn an_ad_on_another_page_is_drift_in_the_report() {
        let (mut live, _) = fixture();
        live.performance.drift = Drift {
            ads: vec![crate::perf::AdDrift {
                campaign: "Feed".into(),
                group: "Discover".into(),
                exported_url: "https://example.com/app".into(),
                live_url: "https://example.com/news".into(),
                ad_type: "Demand Gen video ad".into(),
            }],
            ..Default::default()
        };
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "## Drift since the last run",
            "- Feed / Discover: Demand Gen video ad runs on https://example.com/news, the last run exported https://example.com/app",
            "An ad listed on another page is the ad that runs.",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
    }

    #[test]
    fn drift_and_what_is_paused_outside_the_run_are_in_the_report() {
        let (mut live, new) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("Drift since the last run"), "{md}");
        assert!(md.contains("left as they are: Rotulos antigo"), "{md}");
        live.performance.drift = Drift {
            campaigns: vec![crate::perf::CampaignDrift {
                name: "Catalogo".into(),
                change: crate::perf::DriftKind::Budget {
                    was: 100.0,
                    now: 150.0,
                },
            }],
            ads: Vec::new(),
            account_budget_pct: None,
        };
        live.performance.outside = vec![crate::perf::OutsideCampaign {
            name: "Rotulos antigo".into(),
            live_status: Some(LiveStatus::Enabled),
            spends_blind: true,
            ..Default::default()
        }];
        live.performance.pause_outside_run = vec!["Rotulos antigo".into()];
        let mut md = String::new();
        performance(&mut md, &live);
        for needle in [
            "## Drift since the last run",
            "changed outside mads (by hand or by auto-applied recommendations)",
            "Catalogo: daily budget is 50% higher than the last run exported",
            "paused by the import (--pause-outside-run): Rotulos antigo",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
        assert!(!md.contains("left as they are"), "{md}");
        let mut md = String::new();
        changes(&mut md, &live, &new, false, &Guardrails::default());
        assert!(
            md.contains("**Rotulos antigo**: outside this run, paused by the import"),
            "{md}"
        );
    }

    #[test]
    fn an_outside_budget_is_in_the_report_and_not_among_the_campaigns_left_alone() {
        let (mut live, new) = fixture();
        let outside = |name: &str, budget| crate::perf::OutsideCampaign {
            name: name.into(),
            live_status: Some(LiveStatus::Enabled),
            budget,
            ..Default::default()
        };
        live.performance.outside = vec![
            outside("Rotulos antigo", Some(145.71)),
            outside("Sem orcamento", None),
        ];
        live.performance.ignored_campaigns = vec!["Rotulos antigo".into(), "Sem orcamento".into()];
        live.performance.outside_budget = ["Rotulos antigo", "Sem orcamento"]
            .map(|name| crate::perf::OutsideBudget {
                name: name.into(),
                daily: Cents(1500),
            })
            .to_vec();
        let mut md = String::new();
        changes(&mut md, &live, &new, true, &Guardrails::default());
        for needle in [
            "**Rotulos antigo**: outside this run, daily budget 145,71 to 15,00 by the import (`--outside-budget`).",
            "**Sem orcamento**: outside this run, daily budget set to 15,00 by the import (`--outside-budget`).",
        ] {
            assert!(md.contains(needle), "missing {needle} in\n{md}");
        }
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("left as they are"), "{md}");
    }

    #[test]
    fn the_report_says_when_the_run_ran_with_no_new_campaigns() {
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("no-new-campaigns"), "{md}");
        live.performance.no_new_campaigns = true;
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(md.contains("`--no-new-campaigns`"), "{md}");
        assert!(md.contains("stays unused"), "{md}");
    }

    /// "Catalogo" is in the run only for its group "tintos". "Marca" and "Antiga" are outside it,
    /// and so is "Nova", which a scope never lets in.
    fn scoped_fixture() -> (Live, Account) {
        let (mut live, mut new) = fixture();
        live.performance.scope = crate::perf::Scope {
            campaigns: Vec::new(),
            groups: vec![crate::perf::ScopedGroup {
                campaign: "Catalogo".into(),
                group: "tintos".into(),
            }],
        };
        live.performance.ignored_campaigns = vec!["Marca".into(), "Antiga".into()];
        live.performance.campaigns[0].live_status = Some(LiveStatus::Paused);
        live.baseline.campaigns.truncate(1);
        live.baseline.campaigns[0].ad_groups.truncate(1);
        live.baseline.campaigns[0].negatives = vec![kw("preço", MatchType::Phrase)];
        new.campaigns.truncate(1);
        new.campaigns[0].negatives = vec![kw("outro", MatchType::Phrase)];
        (live, new)
    }

    #[test]
    fn a_scoped_report_opens_with_the_scope_and_names_nothing_outside_it_as_changed() {
        let (live, new) = scoped_fixture();
        let mut perf = String::new();
        performance(&mut perf, &live);
        let first: Vec<&str> = perf.lines().take(3).collect();
        let line =
            "This run is limited to: groups Catalogo / tintos. Everything else is left as it is.";
        assert!(first.contains(&line), "{first:?}");
        assert!(
            !perf.contains("no-new-campaigns"),
            "the scope line says it: {perf}"
        );
        assert!(
            perf.contains("Not part of this run, left as they are: Marca, Antiga."),
            "{perf}"
        );
        let mut md = String::new();
        changes(&mut md, &live, &new, true, &Guardrails::default());
        for out in ["Marca", "Antiga", "Nova"] {
            for l in md.lines().chain(perf.lines()).filter(|l| l.contains(out)) {
                let allowed = l.starts_with("Not part of this run, left as they are")
                    || l.starts_with("This run is limited to");
                assert!(allowed, "'{out}' is named outside the scope: {l}");
            }
        }
        assert!(!md.contains("comes enabled"), "{md}");
        assert!(!md.contains("campaign: negatives"), "{md}");
        assert!(!md.contains("daily budget"), "{md}");
        assert!(!md.contains("dropped"), "{md}");
        assert!(md.contains("**Catalogo**"), "{md}");
    }

    #[test]
    fn a_whole_campaign_scope_says_so_and_a_run_with_no_scope_has_no_scope_line() {
        let (mut live, _) = fixture();
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(!md.contains("limited to"), "{md}");
        live.performance.scope = crate::perf::Scope {
            campaigns: vec!["Catalogo".into(), "Marca".into()],
            groups: Vec::new(),
        };
        let mut md = String::new();
        performance(&mut md, &live);
        assert!(
            md.contains(
                "This run is limited to: Catalogo, Marca. Everything else is left as it is."
            ),
            "{md}"
        );
    }

    #[test]
    fn the_scope_line_says_which_flags_change_campaigns_outside_the_scope() {
        let (mut live, _) = scoped_fixture();
        let first = |live: &Live| {
            let mut md = String::new();
            performance(&mut md, live);
            md.lines()
                .find(|l| l.starts_with("This run is limited to"))
                .unwrap_or_default()
                .to_string()
        };
        live.performance.pause_outside_run = vec!["Antiga".into()];
        let line = first(&live);
        assert!(
            line.ends_with(
                "Campaigns outside the scope are changed only by --pause-outside-run, and the report lists which ones."
            ),
            "{line}"
        );
        assert!(!line.contains("Everything else"), "{line}");
        live.performance.outside_budget = vec![crate::perf::OutsideBudget {
            name: "Marca".into(),
            daily: crate::google::Cents(1000),
        }];
        let line = first(&live);
        assert!(
            line.contains("changed only by --pause-outside-run and --outside-budget,"),
            "{line}"
        );
        live.performance.pause_outside_run.clear();
        let line = first(&live);
        assert!(line.contains("changed only by --outside-budget,"), "{line}");
        assert!(!line.contains("Everything else"), "{line}");
    }

    #[test]
    fn a_campaign_kept_for_its_groups_that_the_plan_left_out_reports_its_groups_only() {
        let (mut live, new) = scoped_fixture();
        let other = Account {
            brand_kit: None,
            campaigns: new.campaigns[..0].to_vec(),
        };
        live.baseline.campaigns[0].ad_groups = vec![group("tintos", 120, vec![])];
        let mut md = String::new();
        changes(&mut md, &live, &other, true, &Guardrails::default());
        assert!(md.contains("**Catalogo**: not in the plan. The campaign stays as it is, and the import pauses only its groups in this run's scope: tintos."), "{md}");
        assert!(!md.contains("dropped, paused by the Editor import"), "{md}");
    }

    /// A live ad of `dg_ad` with the texts `H`/`D`, so another ad can share them.
    fn dg_ad_with_texts(id: &str, ad_type: &str, texts: &str) -> crate::perf::AdPerf {
        let text = |t: String| crate::perf::AdText { text: t, pin: None };
        let mut ad = dg_ad(id, ad_type, crate::perf::LiveStatus::Enabled);
        ad.final_url = "https://example.com/".into();
        ad.headlines = vec![text(format!("Head {texts}"))];
        ad.descriptions = vec![text(format!("Desc {texts}"))];
        ad
    }

    #[test]
    fn a_replaced_ad_warns_about_pictures_right_under_changes() {
        let md = feed_with_ads(vec![dg_ad_with_texts("101", "Demand Gen image ad", "a")]);
        let after = md.split("## Changes\n\n").nth(1).unwrap();
        assert!(after.starts_with("> **Pictures first.**"), "{md}");
        assert!(
            after.lines().next().unwrap().contains("Feed / loja"),
            "{md}"
        );
        assert!(
            after.contains("takes no pictures and no logo from a CSV"),
            "{md}"
        );
        assert!(md.contains("`google-ads/editor/pause-old-ads.csv`"), "{md}");
    }

    #[test]
    fn a_replaced_app_group_warns_about_pictures_too() {
        use crate::{google::CampaignKind::AppInstalls, perf::LiveStatus::Enabled};
        let (mut live, mut acc) = fixture();
        live.baseline.campaigns = vec![feed(AppInstalls, "https://example.com/app")];
        live.performance.campaigns.clear();
        live_enabled(&mut live, "Feed");
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "loja".into(),
            ads: vec![dg_ad("102", "App ad", Enabled)],
            ..Default::default()
        }];
        let mut new = feed(AppInstalls, "https://example.com/app");
        new.asset_groups[0] = asset_group("loja", &["A", "C"]);
        acc.campaigns = vec![new];
        let md = changes_md(&live, &acc);
        assert!(md.contains("**Pictures first.**"), "{md}");
    }

    #[test]
    fn a_group_that_keeps_its_ad_has_no_pictures_warning() {
        let md = dg_with_ads(
            crate::google::CampaignKind::DemandGen,
            vec![dg_ad(
                "101",
                "Demand Gen image ad",
                crate::perf::LiveStatus::Enabled,
            )],
        );
        assert!(!md.contains("Pictures first"), "{md}");
    }

    #[test]
    fn a_video_ad_with_the_texts_of_the_paused_image_ad_is_called_dependent() {
        let md = feed_with_ads(vec![
            dg_ad_with_texts("101", "Demand Gen image ad", "same"),
            dg_ad_with_texts("102", "Demand Gen video ad", "same"),
        ]);
        let image = "(ad id 101) is paused by the second import (`editor/pause-old-ads.csv`), after the new ad posts";
        assert!(md.contains(image), "{md}");
        let video = "loja: the live Demand Gen video ad on https://example.com/ (ad id 102) was built from the image ad above";
        assert!(md.contains(video), "{md}");
        assert!(md.contains("likely pauses it with that ad"), "{md}");
        assert!(
            md.contains("enable it there again if it was not meant to stop"),
            "{md}"
        );
        assert!(!md.contains("stays on"), "{md}");
        assert!(!md.contains("keeps serving as it is"), "{md}");
        assert!(
            !md.contains("Demand Gen video ads left out of the files"),
            "{md}"
        );
    }

    #[test]
    fn a_video_ad_with_other_texts_still_stays_on() {
        let md = feed_with_ads(vec![
            dg_ad_with_texts("101", "Demand Gen image ad", "image"),
            dg_ad_with_texts("102", "Demand Gen video ad", "video"),
        ]);
        assert!(
            md.contains("(ad id 102) stays on, because the Editor file cannot write that ad type"),
            "{md}"
        );
        assert!(!md.contains("was built from the image ad"), "{md}");
    }
}
