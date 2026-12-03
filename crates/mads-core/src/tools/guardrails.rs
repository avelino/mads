//! `[guardrails]` of `business.toml`, enforced next to E27 when the plan is set on a live
//! account. A cap that only reached the prompt would be a suggestion: these checks refuse.

use serde_json::{Value, json};

use super::output::cents_to_f64;
use crate::{
    google::{Campaign, Cents, Issue, normalize},
    input::{Guardrails, Input},
    perf::{Live, no_budget_message},
};

/// E41 and E42 of a plan on a live account.
pub(super) fn check(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    account_cap(campaigns, live, g, issues);
    no_increase(campaigns, live, g, issues);
}

/// E41: the run plus the enabled campaigns outside it stay under `max_account_daily`. The
/// campaigns outside keep the budget they have: the plan cannot lower them, so the whole raise
/// is paid by the plan. An enabled campaign outside with no budget in the reports is a spend
/// nobody can count, so it fails the check instead of counting as 0.
fn account_cap(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    let Some(cap) = g.max_account_daily else {
        return;
    };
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
        match o.budget {
            Some(b) => sum = Cents(sum.0 + (b * 100.0).round() as u64),
            None => unknown.push(o.name.clone()),
        }
    }
    (sum, unknown)
}

/// What a campaign runs with now: the budget the campaigns report reads, else the one the base
/// run exported. None: the account never ran it.
pub(super) fn current_budget(live: &Live, name: &str) -> Option<Cents> {
    let reported = live
        .performance
        .campaign(name)
        .and_then(|p| p.budget)
        .map(|b| Cents((b * 100.0).round() as u64));
    reported.or_else(|| ran(live, name).map(|c| c.daily_budget))
}

fn ran<'a>(live: &'a Live, name: &str) -> Option<&'a Campaign> {
    let key = normalize(name);
    live.baseline
        .campaigns
        .iter()
        .find(|c| normalize(&c.name) == key)
}

/// E42: a campaign of `no_budget_increase` keeps the budget it runs with or gets less.
fn no_increase(campaigns: &[Campaign], live: &Live, g: &Guardrails, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        if !g.blocks_increase(&c.name) {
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

/// The final URL the group of a campaign ran with: its ad group in the base run, else its asset
/// group (Demand Gen), else what the base plan wrote for it.
pub(super) fn locked_url<'a>(ran: &'a Campaign, group: &str) -> Option<&'a str> {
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

/// The baseline campaign whose group URLs are locked, when the lock is on.
pub(super) fn locked_campaign<'a>(
    live: Option<&'a Live>,
    g: &Guardrails,
    name: &str,
) -> Option<&'a Campaign> {
    live.filter(|_| g.lock_final_urls)
        .and_then(|live| ran(live, name))
}

/// The `guardrails` block of `get_business` on a live account: what the plan has to split
/// inside, in numbers.
pub(super) fn view(input: &Input, live: &Live) -> Option<Value> {
    let g = &input.guardrails;
    if g.is_empty() {
        return None;
    }
    let mut out = json!({
        "rule": "hard limits of the advertiser: a plan that crosses one is refused (E41, E42, E43)",
        "lock_final_urls": g.lock_final_urls,
        "lock_networks": g.lock_networks,
    });
    if let Some(cap) = g.max_account_daily {
        let outside = live.performance.outside_enabled_daily();
        out["max_account_daily"] = json!(cents_to_f64(cap));
        out["outside_daily"] = json!(cents_to_f64(outside));
        out["room_for_the_run"] = json!(cents_to_f64(Cents(cap.0.saturating_sub(outside.0))));
    }
    if !g.no_budget_increase.is_empty() {
        let listed: Vec<Value> = g
            .no_budget_increase
            .iter()
            .map(|name| {
                let now = current_budget(live, name);
                json!({"name": name, "daily_budget": now.map(cents_to_f64)})
            })
            .collect();
        out["no_budget_increase"] = json!(listed);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{AssetGroup, CampaignKind, PlannedAdGroup};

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

    #[test]
    fn an_asset_group_locks_the_url_it_ran_with() {
        let c = demand_gen();
        assert_eq!(locked_url(&c, " FEED "), Some("https://example.com/plans"));
        assert_eq!(
            locked_url(&c, "offer"),
            Some("https://example.com/pricing"),
            "a group only the base plan wrote keeps what the plan wrote"
        );
        assert_eq!(locked_url(&c, "new group"), None);
    }

    #[test]
    fn the_lock_reads_the_baseline_only_when_it_is_on() {
        let live = Live {
            baseline: crate::google::Account {
                brand_kit: None,
                campaigns: vec![demand_gen()],
            },
            performance: Default::default(),
        };
        let off = Guardrails::default();
        assert!(locked_campaign(Some(&live), &off, "Acme - Feed").is_none());
        let on = Guardrails {
            lock_final_urls: true,
            ..Default::default()
        };
        assert!(locked_campaign(Some(&live), &on, "acme - feed").is_some());
        assert!(locked_campaign(Some(&live), &on, "Acme - Other").is_none());
        assert!(locked_campaign(None, &on, "Acme - Feed").is_none());
    }
}
