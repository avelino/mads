//! Structural actions against a live account. What exists and what was dropped is decided by
//! `editor.rs` (`dropped_items`, `is_live`, `same_name`): this file only maps it to rows.

use super::images::is_image_campaign;
use super::{
    CampaignRow, CatalogRow, DESCRIPTIONS, FixedRow, HEADLINES, Package, StructAction, catalog_row,
    headline_1, is_automated,
};
use crate::google::editor::{
    Dropped, baseline_campaign, dropped_items, is_live, money, outside_budgets, outside_to_pause,
    same_name,
};
use crate::google::{Account, AdGroup, Campaign, CampaignKind, Cents, Keyword};
use crate::input::Input;
use crate::perf::Live;

/// `Edit` for a campaign the live account serves, `Add` otherwise.
pub(super) fn campaign_action(live: Option<&Live>, c: &Campaign) -> StructAction {
    if live.is_some_and(|l| is_live(l, &c.name)) {
        StructAction::Edit
    } else {
        StructAction::Add
    }
}

/// `Edit` when the live account already has this ad group, `Add` otherwise.
pub(super) fn ad_group_action(live: Option<&Live>, c: &Campaign, ag: &AdGroup) -> StructAction {
    if live.and_then(|l| live_group(l, c, ag)).is_some() {
        StructAction::Edit
    } else {
        StructAction::Add
    }
}

/// `Edit` when the live ad group already has the keyword with that match type, `Add` otherwise.
pub(super) fn keyword_action(
    live: Option<&Live>,
    c: &Campaign,
    ag: &AdGroup,
    k: &Keyword,
) -> StructAction {
    let exists = live.and_then(|l| live_group(l, c, ag)).is_some_and(|g| {
        g.keywords
            .iter()
            .any(|o| o.match_type == k.match_type && same_name(&o.text, &k.text))
    });
    if exists {
        StructAction::Edit
    } else {
        StructAction::Add
    }
}

/// The live ad group `ag` matches by name. None when the campaign or the group is new.
fn live_group<'a>(live: &'a Live, c: &Campaign, ag: &AdGroup) -> Option<&'a AdGroup> {
    if !is_live(live, &c.name) {
        return None;
    }
    baseline_campaign(live, &c.name)?
        .ad_groups
        .iter()
        .find(|g| same_name(&g.name, &ag.name))
}

/// Pause rows for what the live account serves and the new plan dropped. A dropped item of an
/// automated campaign stays in `Catalog` as inactive, so the daily track pauses its ad group.
pub(super) fn dropped(live: &Live, account: &Account, input: &Input, p: &mut Package) {
    for d in dropped_items(live, &input.guardrails, account) {
        match d {
            // `images.rs` pauses the image campaigns.
            Dropped::Campaign { name } if !is_image_campaign(live, name) => {
                p.campaigns.push(paused_campaign(live, name));
            }
            Dropped::AdGroup { campaign, name } if is_automated(campaign) => {
                let listed = p
                    .catalog
                    .iter()
                    .any(|r| r.campaign_key == campaign.slug && same_name(&r.item, name));
                if !listed {
                    p.catalog.push(inactive_item(input, campaign, name));
                }
            }
            Dropped::AdGroup { campaign, name } if campaign.kind == CampaignKind::Search => {
                p.fixed.push(paused_fixed(campaign, name, "", ""));
            }
            Dropped::Keyword {
                campaign,
                group,
                text,
                match_type,
            } if campaign.kind == CampaignKind::Search && !is_automated(campaign) => {
                p.fixed.push(paused_fixed(
                    campaign,
                    &group.name,
                    text,
                    match_type.label(),
                ));
            }
            Dropped::Campaign { .. }
            | Dropped::AdGroup { .. }
            | Dropped::Keyword { .. }
            | Dropped::AssetGroup { .. }
            | Dropped::Ad { .. }
            | Dropped::AdTest { .. }
            | Dropped::AdHeld { .. }
            | Dropped::LiveAd { .. }
            | Dropped::AssetAd { .. }
            | Dropped::AppAdHeld { .. } => {}
        }
    }
    for name in outside_to_pause(live, account) {
        p.campaigns.push(paused_campaign(live, name));
    }
    for (name, daily) in outside_budgets(live, account) {
        p.campaigns.push(budgeted_campaign(live, name, daily));
    }
}

/// Only the key and the name: the row pauses the campaign and changes nothing else.
fn paused_campaign(live: &Live, name: &str) -> CampaignRow {
    CampaignRow {
        action: StructAction::Pause,
        ..named_campaign(live, name)
    }
}

/// Only the key, the name and the budget: an `Edit` row with no status leaves the rest alone.
fn budgeted_campaign(live: &Live, name: &str, daily: Cents) -> CampaignRow {
    CampaignRow {
        budget: money(daily),
        budget_type: "Daily".into(),
        action: StructAction::Edit,
        ..named_campaign(live, name)
    }
}

/// The key of a campaign outside the run. A name with no ASCII letter or digit has an empty slug
/// and S1 would blank its row, so it keeps the name: a slug is never empty, so no other key
/// equals it.
fn outside_key(name: &str) -> String {
    let slug = crate::input::slugify(name);
    if slug.is_empty() {
        name.trim().to_string()
    } else {
        slug
    }
}

fn named_campaign(live: &Live, name: &str) -> CampaignRow {
    let key = baseline_campaign(live, name)
        .map(|c| c.slug.clone())
        .unwrap_or_else(|| outside_key(name));
    CampaignRow {
        key,
        name: name.into(),
        ..CampaignRow::default()
    }
}

/// An empty `keyword` pauses the whole ad group.
fn paused_fixed(c: &Campaign, ad_group: &str, keyword: &str, match_type: &str) -> FixedRow {
    // A pause of the whole group (empty keyword) pauses the group; a pause of one keyword keeps
    // the group as Edit so S3 does not try to re-add it.
    let group_action = if keyword.is_empty() {
        StructAction::Pause
    } else {
        StructAction::Edit
    };
    FixedRow {
        action: StructAction::Pause,
        group_action,
        campaign_key: c.slug.clone(),
        campaign: c.name.clone(),
        ad_group: ad_group.into(),
        keyword: keyword.into(),
        match_type: match_type.into(),
        max_cpc: String::new(),
        final_url: String::new(),
        path1: String::new(),
        path2: String::new(),
        headlines: vec![String::new(); HEADLINES],
        descriptions: vec![String::new(); DESCRIPTIONS],
        label: String::new(),
    }
}

/// The catalog item the dropped ad group was named after. A group with no such item keeps its
/// name, which is what the feed matches against `Account Status`.
fn inactive_item(input: &Input, c: &Campaign, name: &str) -> CatalogRow {
    match input.catalog.iter().find(|i| same_name(&i.name, name)) {
        Some(item) => catalog_row(item, c, false, item.name.to_lowercase()),
        None => CatalogRow {
            item_id: String::new(),
            item: name.into(),
            category: String::new(),
            campaign_key: c.slug.clone(),
            active: false,
            keyword: name.to_lowercase(),
            final_url: String::new(),
            headline_1: headline_1(name),
        },
    }
}
