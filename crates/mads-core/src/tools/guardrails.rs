//! `[guardrails]` of `business.toml`, enforced next to E27 when the plan is set on a live
//! account. A cap that only reached the prompt would be a suggestion: these checks refuse.

use serde_json::{Value, json};

use super::output::cents_to_f64;
use crate::{
    google::{Campaign, Cents, Issue, normalize},
    input::{Guardrails, Input, page_key},
    perf::{AdPerf, Live, LiveStatus, no_budget_message, no_campaigns_report_message},
};

/// E41, E42, E44 and E46 of a plan on a live account.
pub(super) fn check(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    account_cap(campaigns, live, g, issues);
    no_increase(campaigns, live, g, issues);
    locked_budget(campaigns, live, g, issues);
}

/// E41: the run plus the enabled campaigns outside it stay under `max_account_daily`. The
/// campaigns outside keep the budget they have, or the one `--outside-budget` gives them: the
/// plan cannot change them, so the whole raise is paid by the plan. An enabled campaign outside with no budget in the reports is a spend
/// nobody can count, so it fails the check instead of counting as 0.
fn account_cap(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    let Some(cap) = g.max_account_daily else {
        return;
    };
    if live.performance.campaigns_unread() {
        issues.push(Issue::error(
            "E41",
            "campaigns",
            no_campaigns_report_message(),
        ));
        return;
    }
    let (outside, unknown) = outside_spend(campaigns, live);
    if !unknown.is_empty() {
        let msg = no_budget_message(&unknown.join(", "));
        issues.push(Issue::error("E41", "campaigns", msg));
        return;
    }
    let run: u64 = campaigns.iter().map(|c| c.daily_budget.0).sum();
    let total = Cents(run + outside.0);
    if total > cap {
        let msg = format!(
            "the account would spend {} a day ({} in the run and {} in enabled campaigns outside it) and guardrails.max_account_daily is {}: lower the plan to {} or less",
            cents_to_f64(total),
            cents_to_f64(Cents(run)),
            cents_to_f64(outside),
            cents_to_f64(cap),
            cents_to_f64(Cents(cap.0.saturating_sub(outside.0)))
        );
        issues.push(Issue::error("E41", "campaigns", msg));
    }
}

/// What the running campaigns outside the run spend a day, and the names of the ones with no
/// budget. A campaign the plan names again is the plan's: it counts once, there.
fn outside_spend(campaigns: &[Campaign], live: &Live) -> (Cents, Vec<String>) {
    let planned: Vec<String> = campaigns.iter().map(|c| normalize(&c.name)).collect();
    let (mut sum, mut unknown) = (Cents(0), Vec::new());
    let own = |name: &str| planned.contains(&normalize(name));
    for o in live.performance.outside_running().filter(|o| !own(&o.name)) {
        match live.performance.outside_daily(o) {
            Some(b) => sum = Cents(sum.0 + b.0),
            None => unknown.push(o.name.clone()),
        }
    }
    (sum, unknown)
}

/// What a campaign runs with now: the budget the campaigns report reads, else the one the
/// report gives a campaign outside the run, else the one the base run exported. None: no source
/// knows it, and no number is made up.
pub(super) fn current_budget(live: &Live, name: &str) -> Option<Cents> {
    let to_cents = |b: f64| Cents((b * 100.0).round() as u64);
    let key = normalize(name);
    let reported = live.performance.campaign(name).and_then(|p| p.budget);
    let outside = || {
        live.performance
            .outside
            .iter()
            .find(|o| normalize(&o.name) == key)
            .and_then(|o| o.budget)
    };
    reported
        .or_else(outside)
        .map(to_cents)
        .or_else(|| ran(live, name).map(|c| c.daily_budget))
}

fn ran<'a>(live: &'a Live, name: &str) -> Option<&'a Campaign> {
    let key = normalize(name);
    live.baseline
        .campaigns
        .iter()
        .find(|c| normalize(&c.name) == key)
}

/// E42: a campaign of `no_budget_increase` keeps the budget it runs with or gets less. A campaign
/// that `lock_budget` also lists is left to E44, so it gets one issue.
fn no_increase(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        if !g.blocks_increase(&c.name) || g.locks_budget(&c.name) {
            continue;
        }
        let Some(now) = current_budget(live, &c.name).filter(|now| c.daily_budget > *now) else {
            continue;
        };
        let msg = format!(
            "'{}' is in guardrails.no_budget_increase: keep its daily budget at {} or lower, and give the rest to another campaign",
            c.name,
            cents_to_f64(now)
        );
        issues.push(Issue::error(
            "E42",
            format!("campaigns[{i}].daily_budget"),
            msg,
        ));
    }
}

/// The daily budget `lock_budget` holds a campaign at: the value the table form sets, else the
/// budget it runs with now. None when the campaign is not locked, or the list form locks one no
/// source knows the budget of.
pub(super) fn locked_target(live: &Live, g: &Guardrails, name: &str) -> Option<Cents> {
    if !g.locks_budget(name) {
        return None;
    }
    g.locked_value(name).or_else(|| current_budget(live, name))
}

/// True when `lock_budget` really holds a campaign: it is listed and its target is known, so E44
/// can check it. The table form always knows it, the list form only when the live budget is known.
/// E27 and the `budget_cap` of `get_business` ask this too, so they step aside only where the lock
/// is enforced and keep their limit where it is not.
pub(super) fn holds_budget(live: &Live, g: &Guardrails, name: &str) -> bool {
    locked_target(live, g, name).is_some()
}

/// E44: a campaign of `lock_budget` keeps its target, up or down: the value the table form sets,
/// else the budget it runs with. A list entry with no known budget is not checked. `budget.daily`
/// is fixed for the run, so the rest of it goes to the other campaigns of the plan.
fn locked_budget(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        let Some(target) = locked_target(live, g, &c.name).filter(|t| c.daily_budget != *t) else {
            continue;
        };
        let rest = "and split the rest of budget.daily among the other campaigns (if budget.daily cannot hold the locked budgets, rerun with a higher --daily-budget)";
        let msg = match (g.locked_value(&c.name), current_budget(live, &c.name)) {
            (Some(_), Some(now)) => format!(
                "'{}' is in guardrails.lock_budget at {}: set its daily budget to {} (it runs with {}), {rest}",
                c.name,
                cents_to_f64(target),
                cents_to_f64(target),
                cents_to_f64(now)
            ),
            (Some(_), None) => format!(
                "'{}' is in guardrails.lock_budget at {}: set its daily budget to {}, {rest}",
                c.name,
                cents_to_f64(target),
                cents_to_f64(target)
            ),
            (None, _) => format!(
                "'{}' is in guardrails.lock_budget: leave its daily budget at {}, {rest}",
                c.name,
                cents_to_f64(target)
            ),
        };
        issues.push(Issue::error(
            "E44",
            format!("campaigns[{i}].daily_budget"),
            msg,
        ));
    }
}

/// E46: a group of `guardrails.final_url_set` is on another page than the forced one.
pub(super) fn forced_issue(name: &str, forced: &str, planned: &str, path: &str) -> Issue {
    let msg = format!(
        "'{name}' is set to {forced} by guardrails.final_url_set: write final_url {forced} (the plan has {planned})"
    );
    Issue::error("E46", path, msg)
}

/// E46 for a group already built: its URL is not on the page `final_url_set` forces.
pub(super) fn forced_url_issue(
    g: &Guardrails,
    campaign: &str,
    group: &str,
    url: &str,
    path: &str,
) -> Option<Issue> {
    let forced = g.forced_page(campaign, group)?;
    (page_key(url) != page_key(forced))
        .then(|| forced_issue(&format!("{campaign} / {group}"), forced, url, path))
}

/// The final URL a group keeps under `lock_final_urls`: the one its enabled ads run with in the
/// Ads report, else the one the base run exported for it.
pub(super) fn locked_url<'a>(live: &'a Live, campaign: &str, group: &str) -> Option<&'a str> {
    live_url(live, campaign, group)
        .or_else(|| ran(live, campaign).and_then(|ran| ran_url(ran, group)))
}

/// The URL of the enabled ad of the group with the most impressions in the Ads report (the first
/// one on a tie). An ad with no status counts as running, like a campaign outside the run. The
/// report reads an asset group of Demand Gen as an ad group. A campaign the plan takes over from
/// outside the run is read from the Ads rows kept for it.
fn live_url<'a>(live: &'a Live, campaign: &str, group: &str) -> Option<&'a str> {
    let key = normalize(group);
    let perf = live
        .performance
        .campaign(campaign)
        .or_else(|| live.performance.outside_ads_of(campaign))?;
    let running = |ad: &&AdPerf| {
        !matches!(ad.status, Some(LiveStatus::Paused | LiveStatus::Removed))
            && !ad.final_url.trim().is_empty()
    };
    let mut best: Option<&AdPerf> = None;
    for ad in perf
        .ad_groups
        .iter()
        .filter(|g| normalize(&g.name) == key)
        .flat_map(|g| g.ads.iter().filter(running))
    {
        if best.is_none_or(|b| ad.metrics.impressions > b.metrics.impressions) {
            best = Some(ad);
        }
    }
    best.map(|ad| ad.final_url.as_str())
}

/// The final URL the group of a campaign ran with in the base run: its ad group, else its asset
/// group (Demand Gen), else what the base plan wrote for it.
fn ran_url<'a>(ran: &'a Campaign, group: &str) -> Option<&'a str> {
    let key = normalize(group);
    let named = |n: &str| normalize(n) == key;
    ran.ad_groups
        .iter()
        .find(|g| named(&g.name))
        .map(|g| g.final_url.as_str())
        .or_else(|| {
            ran.asset_groups
                .iter()
                .find(|g| named(&g.name))
                .map(|g| g.final_url.as_str())
        })
        .or_else(|| {
            ran.planned_ad_groups
                .iter()
                .find(|g| named(&g.name))
                .map(|g| g.final_url.as_str())
        })
        .filter(|url| !url.trim().is_empty())
}

/// The live account whose group URLs are locked, when the lock is on.
pub(super) fn locked_live<'a>(live: Option<&'a Live>, g: &Guardrails) -> Option<&'a Live> {
    live.filter(|_| g.lock_final_urls)
}

/// The `guardrails` block of `get_business` on a live account: what the plan has to split
/// inside, in numbers.
pub(super) fn view(input: &Input, live: &Live) -> Option<Value> {
    let g = &input.guardrails;
    if g.is_empty() {
        return None;
    }
    let mut out = json!({
        "rule": "hard limits of the advertiser: a plan that crosses one is refused (E41 to E44, E46)",
        "lock_final_urls": g.lock_final_urls,
        "lock_networks": g.lock_networks,
    });
    // Named only when it is on: the prompts read its presence as the advertiser's wish.
    if g.rewrite_only_on_findings {
        out["rewrite_only_on_findings"] = json!(true);
    }
    if g.lock_final_urls && !g.final_url_allow.is_empty() {
        out["final_url_allow"] = json!(g.final_url_allow);
    }
    if !g.final_url_set.is_empty() {
        let entries: Vec<Value> = g
            .final_url_set
            .iter()
            .map(|(name, url)| {
                let runs_on = name
                    .split_once(" / ")
                    .and_then(|(c, grp)| locked_url(live, c, grp));
                json!({"name": name, "final_url": url, "runs_on": runs_on})
            })
            .collect();
        out["final_url_set"] = json!(entries);
    }
    if let Some(cap) = g.max_account_daily {
        let outside = live.performance.outside_enabled_daily();
        out["max_account_daily"] = json!(cents_to_f64(cap));
        out["outside_daily"] = json!(cents_to_f64(outside));
        out["room_for_the_run"] = json!(cents_to_f64(Cents(cap.0.saturating_sub(outside.0))));
    }
    if !g.no_budget_increase.is_empty() {
        out["no_budget_increase"] = json!(with_budgets(live, &g.no_budget_increase));
    }
    let mut locked = with_budgets(live, &g.lock_budget);
    for (name, value) in &g.lock_budget_at {
        let mut entry = with_budget(live, name);
        entry["locked_budget"] = json!(cents_to_f64(*value));
        locked.push(entry);
    }
    if !locked.is_empty() {
        out["lock_budget"] = json!(locked);
    }
    Some(out)
}

/// Each listed campaign with the daily budget it runs with, null when no source knows it.
fn with_budgets(live: &Live, names: &[String]) -> Vec<Value> {
    names.iter().map(|name| with_budget(live, name)).collect()
}

fn with_budget(live: &Live, name: &str) -> Value {
    json!({"name": name, "daily_budget": current_budget(live, name).map(cents_to_f64)})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{AssetGroup, CampaignKind, PlannedAdGroup};
    use crate::perf::{AdGroupPerf, CampaignPerf, Metrics, Performance};

    fn demand_gen() -> Campaign {
        let asset = AssetGroup {
            name: "Feed".into(),
            final_url: "https://example.com/plans".into(),
            business_name: "Acme".into(),
            headlines: Vec::new(),
            long_headlines: Vec::new(),
            descriptions: Vec::new(),
            search_themes: Vec::new(),
            images: Vec::new(),
        };
        let planned = PlannedAdGroup {
            name: "Offer".into(),
            theme: "offer".into(),
            entity_ids: Vec::new(),
            final_url: "https://example.com/pricing".into(),
        };
        Campaign {
            name: "Acme - Feed".into(),
            slug: "acme-feed".into(),
            kind: CampaignKind::DemandGen,
            app_store: None,
            intent: crate::google::Intent::Generic,
            daily_budget: Cents(1000),
            bid_strategy: crate::google::BidStrategy::MaximizeClicks { max_cpc: None },
            rationale: String::new(),
            planned_ad_groups: vec![planned],
            ad_groups: Vec::new(),
            asset_groups: vec![asset],
            negatives: Vec::new(),
            assets: None,
        }
    }

    fn live_with(baseline: Vec<Campaign>, performance: Performance) -> Live {
        Live {
            baseline: crate::google::Account {
                brand_kit: None,
                campaigns: baseline,
            },
            performance,
        }
    }

    fn ad(url: &str, status: Option<LiveStatus>, impressions: u64) -> AdPerf {
        AdPerf {
            status,
            final_url: url.into(),
            metrics: Metrics {
                impressions,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A report with the campaign "Acme - Feed" and one group holding `ads`.
    fn reported(group: &str, ads: Vec<AdPerf>) -> Performance {
        Performance {
            campaigns: vec![CampaignPerf {
                name: "Acme - Feed".into(),
                ad_groups: vec![AdGroupPerf {
                    name: group.into(),
                    ads,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn an_asset_group_locks_the_url_it_ran_with() {
        let c = demand_gen();
        assert_eq!(ran_url(&c, " FEED "), Some("https://example.com/plans"));
        assert_eq!(
            ran_url(&c, "offer"),
            Some("https://example.com/pricing"),
            "a group only the base plan wrote keeps what the plan wrote"
        );
        assert_eq!(ran_url(&c, "new group"), None);
    }

    #[test]
    fn the_lock_reads_the_account_only_when_it_is_on() {
        let live = live_with(vec![demand_gen()], Default::default());
        let off = Guardrails::default();
        assert!(locked_live(Some(&live), &off).is_none());
        let on = Guardrails {
            lock_final_urls: true,
            ..Default::default()
        };
        assert!(locked_live(Some(&live), &on).is_some());
        assert!(locked_live(None, &on).is_none());
    }

    #[test]
    fn an_enabled_ad_beats_the_base_run() {
        let ads = vec![
            ad("https://example.com/old", Some(LiveStatus::Paused), 900),
            ad("https://example.com/few", Some(LiveStatus::Enabled), 5),
            ad("https://example.com/most", None, 50),
            ad("https://example.com/tie", Some(LiveStatus::Enabled), 50),
        ];
        let live = live_with(vec![demand_gen()], reported(" FEED ", ads));
        assert_eq!(
            locked_url(&live, "acme - feed", "Feed"),
            Some("https://example.com/most"),
            "most impressions, the first one on a tie, no status counts as running"
        );
    }

    #[test]
    fn a_paused_ad_or_one_with_no_url_falls_back_to_the_base_run() {
        let ads = vec![
            ad("https://example.com/old", Some(LiveStatus::Paused), 9),
            ad("https://example.com/gone", Some(LiveStatus::Removed), 9),
            ad("  ", Some(LiveStatus::Enabled), 9),
        ];
        let live = live_with(vec![demand_gen()], reported("Feed", ads));
        assert_eq!(
            locked_url(&live, "Acme - Feed", "Feed"),
            Some("https://example.com/plans")
        );
    }

    #[test]
    fn a_group_only_the_report_has_is_locked_and_an_unknown_one_is_free() {
        let enabled = ad("https://example.com/new", Some(LiveStatus::Enabled), 1);
        let live = live_with(vec![demand_gen()], reported("Report only", vec![enabled]));
        assert_eq!(
            locked_url(&live, "Acme - Feed", "report only"),
            Some("https://example.com/new")
        );
        assert_eq!(locked_url(&live, "Acme - Feed", "Nothing"), None);
        assert_eq!(locked_url(&live, "Acme - Other", "Report only"), None);
    }

    fn outside(name: &str, budget: Option<f64>) -> crate::perf::OutsideCampaign {
        crate::perf::OutsideCampaign {
            name: name.into(),
            budget,
            ..Default::default()
        }
    }

    #[test]
    fn the_budget_of_an_outside_campaign_is_the_one_the_report_shows() {
        let performance = Performance {
            outside: vec![
                outside("Acme - Legacy", Some(25.0)),
                outside("Acme - Blind", None),
            ],
            ..Default::default()
        };
        let live = live_with(vec![demand_gen()], performance);
        assert_eq!(current_budget(&live, " ACME - legacy "), Some(Cents(2500)));
        assert_eq!(current_budget(&live, "Acme - Blind"), None);
        assert_eq!(current_budget(&live, "Acme - Feed"), Some(Cents(1000)));
    }
}
