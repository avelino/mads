//! `--only-campaign` and `--only-group`: which part of the base account the new run may change.
//! Names are read against the base run's account, so a group that only the reports have cannot be
//! named.

use super::OptimizeError;
use crate::{
    google::{Account, Campaign, normalize},
    perf::{Scope, ScopedGroup},
};

const SEP: &str = " / ";

/// The scope the flags name, with each name spelled as the account spells it. Nothing is written
/// when a name matches no campaign or group, or a plain group name matches more than one.
pub fn resolve(
    account: &Account,
    only_campaigns: &[String],
    only_groups: &[String],
) -> Result<Scope, OptimizeError> {
    let mut scope = Scope::default();
    for want in only_campaigns {
        let key = normalize(want);
        let found = account
            .campaigns
            .iter()
            .find(|c| normalize(&c.name) == key)
            .ok_or_else(|| {
                OptimizeError::Scope(format!(
                    "--only-campaign '{want}': the base run has no campaign with this name"
                ))
            })?;
        if !scope.has_campaign(&found.name) {
            scope.campaigns.push(found.name.clone());
        }
    }
    for want in only_groups {
        let found = groups_named(account, want);
        let [one] = found.as_slice() else {
            return Err(group_error(want, &found));
        };
        if !scope.groups.contains(one) {
            scope.groups.push(one.clone());
        }
    }
    // A group of a campaign that is in as a whole says nothing more.
    let whole = scope.clone();
    scope.groups.retain(|g| !whole.has_campaign(&g.campaign));
    Ok(scope)
}

/// Every group the name can mean: the plain name in any campaign, and `Campaign / Group` at each
/// place a campaign name with " / " could split.
fn groups_named(account: &Account, want: &str) -> Vec<ScopedGroup> {
    let mut found: Vec<ScopedGroup> = Vec::new();
    let mut add = |campaign: &Campaign, group: &str| {
        let pair = ScopedGroup {
            campaign: campaign.name.clone(),
            group: group.to_string(),
        };
        let same = |o: &ScopedGroup| {
            normalize(&o.campaign) == normalize(&pair.campaign)
                && normalize(&o.group) == normalize(&pair.group)
        };
        if !found.iter().any(same) {
            found.push(pair);
        }
    };
    for (campaign, group) in group_names(account) {
        if normalize(group) == normalize(want) {
            add(campaign, group);
        }
    }
    for (at, _) in want.match_indices(SEP) {
        let (left, right) = (&want[..at], &want[at + SEP.len()..]);
        for (campaign, group) in group_names(account) {
            if normalize(&campaign.name) == normalize(left) && normalize(group) == normalize(right)
            {
                add(campaign, group);
            }
        }
    }
    found
}

/// Every group of the account with its campaign: ad groups, asset groups and planned groups.
fn group_names(account: &Account) -> impl Iterator<Item = (&Campaign, &str)> {
    account.campaigns.iter().flat_map(|c| {
        let ad = c.ad_groups.iter().map(|g| g.name.as_str());
        let asset = c.asset_groups.iter().map(|g| g.name.as_str());
        let planned = c.planned_ad_groups.iter().map(|g| g.name.as_str());
        ad.chain(asset).chain(planned).map(move |g| (c, g))
    })
}

fn group_error(want: &str, found: &[ScopedGroup]) -> OptimizeError {
    if found.is_empty() {
        return OptimizeError::Scope(format!(
            "--only-group '{want}': no ad group or asset group of the base run has this name (a group only the reports know cannot be named)"
        ));
    }
    let forms: Vec<String> = found
        .iter()
        .map(|g| format!("'{}{SEP}{}'", g.campaign, g.group))
        .collect();
    OptimizeError::Scope(format!(
        "--only-group '{want}' is ambiguous, {} groups have this name: use one of {}",
        found.len(),
        forms.join(", ")
    ))
}

/// Drops the campaigns outside the scope and, from a campaign that is in only for some groups,
/// the groups outside it. What is left is the run's account: the rest is outside the run.
pub fn filter(account: &mut Account, scope: &Scope) {
    account.campaigns.retain(|c| scope.in_scope(&c.name));
    for c in &mut account.campaigns {
        if !scope.group_only(&c.name) {
            continue;
        }
        let name = c.name.clone();
        c.ad_groups.retain(|g| scope.group_in(&name, &g.name));
        c.asset_groups.retain(|g| scope.group_in(&name, &g.name));
        c.planned_ad_groups
            .retain(|g| scope.group_in(&name, &g.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{AdGroup, AssetGroup, BidStrategy, Cents, Intent, PlannedAdGroup, Rsa};

    fn ad_group(name: &str) -> AdGroup {
        AdGroup {
            main_keyword: String::new(),
            name: name.into(),
            default_cpc: Cents(100),
            cpc_rationale: String::new(),
            final_url: String::new(),
            keywords: Vec::new(),
            negatives: Vec::new(),
            rsa: Rsa::default(),
        }
    }

    fn asset_group(name: &str) -> AssetGroup {
        AssetGroup {
            name: name.into(),
            final_url: String::new(),
            business_name: String::new(),
            headlines: Vec::new(),
            long_headlines: Vec::new(),
            descriptions: Vec::new(),
            search_themes: Vec::new(),
            images: Vec::new(),
        }
    }

    fn campaign(name: &str, groups: &[&str]) -> Campaign {
        Campaign {
            app_store: None,
            kind: Default::default(),
            asset_groups: Vec::new(),
            name: name.into(),
            slug: crate::input::slugify(name),
            intent: Intent::Generic,
            daily_budget: Cents(5000),
            bid_strategy: BidStrategy::ManualCpc,
            rationale: String::new(),
            planned_ad_groups: groups
                .iter()
                .map(|g| PlannedAdGroup {
                    name: (*g).into(),
                    theme: (*g).into(),
                    entity_ids: Vec::new(),
                    final_url: String::new(),
                })
                .collect(),
            ad_groups: groups.iter().map(|g| ad_group(g)).collect(),
            negatives: Vec::new(),
            assets: None,
        }
    }

    fn account() -> Account {
        let mut discover = campaign("Shop - Discover", &[]);
        discover.asset_groups = vec![asset_group("Discover wines")];
        Account {
            brand_kit: None,
            campaigns: vec![
                campaign("Shop - Search", &["Red wines", "White wines"]),
                campaign("Shop / Wines", &["Red wines", "Rose"]),
                discover,
            ],
        }
    }

    fn names(a: &Account) -> Vec<&str> {
        a.campaigns.iter().map(|c| c.name.as_str()).collect()
    }

    fn only_groups(want: &[&str]) -> Result<Scope, OptimizeError> {
        let want: Vec<String> = want.iter().map(|w| (*w).into()).collect();
        resolve(&account(), &[], &want)
    }

    fn message(r: Result<Scope, OptimizeError>) -> String {
        r.unwrap_err().to_string()
    }

    #[test]
    fn an_unknown_campaign_is_refused_and_named() {
        let r = resolve(&account(), &["Nowhere".into()], &[]);
        let m = message(r);
        assert!(m.contains("--only-campaign 'Nowhere'"), "{m}");
        let ok = resolve(&account(), &["shop - SEARCH".into()], &[]).unwrap();
        assert_eq!(ok.campaigns, ["Shop - Search"], "spelled as the account");
    }

    #[test]
    fn an_unknown_group_is_refused_and_named() {
        let m = message(only_groups(&["Nowhere"]));
        assert!(m.contains("--only-group 'Nowhere'"), "{m}");
        assert!(m.contains("no ad group or asset group"), "{m}");
    }

    #[test]
    fn a_plain_group_name_in_two_campaigns_lists_the_full_forms() {
        let m = message(only_groups(&["Red wines"]));
        assert!(m.contains("ambiguous"), "{m}");
        assert!(m.contains("'Shop - Search / Red wines'"), "{m}");
        assert!(m.contains("'Shop / Wines / Red wines'"), "{m}");
    }

    #[test]
    fn a_unique_plain_name_and_the_full_form_both_resolve() {
        let plain = only_groups(&["discover WINES"]).unwrap();
        assert_eq!(plain.groups.len(), 1);
        assert_eq!(plain.groups[0].campaign, "Shop - Discover");
        assert_eq!(plain.groups[0].group, "Discover wines");
        let full = only_groups(&["Shop - Search / Red wines"]).unwrap();
        assert_eq!(full.groups[0].campaign, "Shop - Search");
    }

    #[test]
    fn a_campaign_name_with_the_separator_resolves_at_the_right_split() {
        let s = only_groups(&["Shop / Wines / Red wines"]).unwrap();
        assert_eq!(s.groups.len(), 1);
        assert_eq!(s.groups[0].campaign, "Shop / Wines");
        assert_eq!(s.groups[0].group, "Red wines");
    }

    #[test]
    fn repeats_and_groups_of_a_whole_campaign_are_dropped() {
        let want = ["Rose".to_string(), "Shop / Wines / Rose".to_string()];
        let s = resolve(&account(), &[], &want).unwrap();
        assert_eq!(s.groups.len(), 1);
        let s = resolve(&account(), &["Shop / Wines".into()], &want).unwrap();
        assert!(s.groups.is_empty(), "the campaign is in whole");
        assert_eq!(s.campaigns, ["Shop / Wines"]);
    }

    #[test]
    fn filter_keeps_whole_campaigns_and_only_the_listed_groups_of_the_others() {
        let want = ["Discover wines".to_string(), "Rose".to_string()];
        let scope = resolve(&account(), &["Shop - Search".into()], &want).unwrap();
        let mut a = account();
        filter(&mut a, &scope);
        assert_eq!(
            names(&a),
            ["Shop - Search", "Shop / Wines", "Shop - Discover"]
        );
        assert_eq!(a.campaigns[0].ad_groups.len(), 2, "whole campaign");
        let wines = &a.campaigns[1];
        assert_eq!(wines.ad_groups.len(), 1);
        assert_eq!(wines.planned_ad_groups.len(), 1);
        assert_eq!(wines.ad_groups[0].name, "Rose");
        assert_eq!(a.campaigns[2].asset_groups.len(), 1);
    }

    #[test]
    fn filter_with_an_empty_scope_changes_nothing() {
        let mut a = account();
        filter(&mut a, &Scope::default());
        assert_eq!(a, account());
    }
}
