use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    MissionTools, ToolOutput, ToolSpec, guardrails,
    output::{cents_to_f64, parse_args, split},
    rules_summary,
    schema::schema_for,
};
use crate::{
    google::{
        Account, BidStrategy, BrandKit, Campaign, CampaignKind, Cents, Intent, Issue,
        PlannedAdGroup, Rules, normalize,
    },
    input::{AppStore, Guardrails, Input, page_key, slugify},
    perf::{AdGroupPerf, Live},
    workspace::Workspace,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QueryCatalogArgs {
    /// Only items of this category (exact, case-insensitive). Empty for all.
    #[serde(default)]
    category: String,
    /// Case-insensitive text searched in id, name and aliases. Empty for all.
    #[serde(default)]
    contains: String,
    #[serde(default)]
    offset: usize,
    /// Page size, at most 200.
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    50
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetBrandKitArgs {
    /// 8 to 12 headlines of at most 30 characters, shared by every ad.
    headlines: Vec<String>,
    /// 2 to 3 descriptions of at most 90 characters, shared by every ad.
    descriptions: Vec<String>,
    /// 2 to 5 competitive differentiators, most important first: what this business offers and
    /// its competitors do not, each a fact of the business description. Every ad builds on them.
    differentiators: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetAccountPlanArgs {
    /// 1 to 5 campaigns. Replaces the previous plan.
    campaigns: Vec<PlanCampaign>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlanCampaign {
    name: String,
    /// Ad format: search (text ads), performance_max or demand_gen (image campaigns).
    #[serde(default)]
    kind: CampaignKind,
    intent: Intent,
    /// Daily budget in account currency units, at most 2 decimals. All campaigns must sum to the account budget.
    daily_budget: f64,
    bid_strategy: PlanBid,
    /// Why this budget share and this bidding.
    rationale: String,
    /// app_installs only: the store of the app to promote. auto takes the only app of the business.
    /// With an app on each store, name one store per campaign.
    #[serde(default)]
    app_store: PlanStore,
    /// Ad groups of a search campaign, asset groups of an image campaign.
    ad_groups: Vec<PlanAdGroup>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlanBid {
    /// search: manual_cpc, or maximize_clicks when the business has no conversion tracking or no
    /// conversion yet. performance_max: maximize_conversions. demand_gen: maximize_clicks or maximize_conversions.
    #[serde(rename = "type")]
    kind: PlanBidType,
    /// search maximize_clicks only: the highest CPC Google may bid, in currency units. Leave out for no cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    max_cpc: Option<f64>,
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum PlanStore {
    #[default]
    Auto,
    GooglePlay,
    AppStore,
}

#[derive(Deserialize, JsonSchema, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum PlanBidType {
    ManualCpc,
    MaximizeClicks,
    MaximizeConversions,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlanAdGroup {
    name: String,
    theme: String,
    /// Catalog ids this ad group covers.
    #[serde(default)]
    entity_ids: Vec<String>,
    /// Landing page. Empty to use the entity page (one entity) or the business URL.
    #[serde(default)]
    final_url: String,
}

pub fn specs() -> Vec<ToolSpec> {
    let spec = |name: &str, description: &str, input_schema: Value| ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema,
    };
    vec![
        spec(
            "get_business",
            "Business profile, account budget and the rules every tool enforces. Call this first.",
            schema_for::<Empty>(),
        ),
        spec(
            "query_catalog",
            "List catalog items (entities that can get their own ad group), with categories and pagination.",
            schema_for::<QueryCatalogArgs>(),
        ),
        spec(
            "set_brand_kit",
            "Set the headlines and descriptions shared by every ad. Replaces the previous kit.",
            schema_for::<SetBrandKitArgs>(),
        ),
        spec(
            "set_account_plan",
            "Define campaigns by format, intent, budget split, bidding and the planned ad or asset groups. Replaces the previous plan.",
            schema_for::<SetAccountPlanArgs>(),
        ),
        spec(
            "finish",
            "Finish the plan mission. Needs the brand kit and the account plan.",
            schema_for::<Empty>(),
        ),
    ]
}

pub async fn call(t: &MissionTools, name: &str, args: Value) -> ToolOutput {
    match name {
        "get_business" => get_business(t).await,
        "query_catalog" => match parse_args(args) {
            Ok(a) => query_catalog(t, a).await,
            Err(e) => e,
        },
        "set_brand_kit" => match parse_args(args) {
            Ok(a) => set_brand_kit(t, a).await,
            Err(e) => e,
        },
        "set_account_plan" => match parse_args(args) {
            Ok(a) => set_account_plan(t, a).await,
            Err(e) => e,
        },
        "finish" => finish(t).await,
        _ => ToolOutput::fail("UNKNOWN_TOOL", name),
    }
}

async fn get_business(t: &MissionTools) -> ToolOutput {
    let ws = t.ws.lock().await;
    let b = &ws.input.budget;
    let mut budget = json!({
        "daily": cents_to_f64(b.daily),
        "currency": b.currency,
        "max_cpc": b.max_cpc.map(cents_to_f64),
        "target_cpa": b.target_cpa.map(cents_to_f64),
        "target_cpi": b.target_cpi.map(cents_to_f64),
    });
    if let Some(target) = b.target_cpa_in_app {
        budget["target_cpa_in_app"] = json!(cents_to_f64(target));
    }
    let mut result = json!({
        "business": ws.input.business,
        "budget": budget,
        "catalog_size": ws.input.catalog.len(),
        "catalog_photos": ws.input.catalog.iter().filter(|c| c.image.is_some()).count(),
        "image_campaigns": with_keep_existing(
            image_availability(t, &ws),
            &ws,
            |k| k.has_images() && k != CampaignKind::AppInstalls,
        ),
        "app_campaigns": with_keep_existing(
            availability(kind_unavailable(t, &ws, CampaignKind::AppInstalls, false)),
            &ws,
            |k| k == CampaignKind::AppInstalls,
        ),
        "apps": ws.input.apps.iter().map(|a| json!({"store": a.store, "id": a.id, "store_url": a.store_url()})).collect::<Vec<_>>(),
        "focus": ws.input.focus,
        "rules": rules_summary(&t.settings),
    });
    if ws.input.strategy.is_some() {
        result["strategy"] = super::business_strategy(&ws.input);
    }
    if !ws.input.research.is_empty() {
        result["research"] = json!(ws.input.research);
    }
    if !ws.input.formats.is_empty() {
        result["required_formats"] = json!(ws.input.formats);
    }
    if !ws.input.campaign_negatives.is_empty() {
        result["required_negatives"] = json!(ws.input.campaign_negatives);
    }
    if let Some(live) = &ws.live {
        if live.performance.no_new_campaigns {
            result["no_new_campaigns"] = json!(true);
        }
        if live.performance.plan_fixed {
            result["plan_fixed"] = json!(true);
        }
        if !live.performance.scope.is_empty() {
            result["scope"] = scope_view(&live.performance.scope);
        }
        if let Some(view) = guardrails::view(&ws.input, live) {
            result["guardrails"] = view;
        }
        let (account, performance) = super::live::business_view(live, b, &ws.input.guardrails);
        result["live_account"] = account;
        result["performance"] = performance;
    }
    ToolOutput::ok(result, &[], "get_business")
}

/// The scope of the run as the agents read it: whole campaigns, and groups as `Campaign / Group`.
fn scope_view(scope: &crate::perf::Scope) -> Value {
    let groups: Vec<String> = scope
        .groups
        .iter()
        .map(|g| format!("{} / {}", g.campaign, g.group))
        .collect();
    json!({"campaigns": scope.campaigns, "groups": groups})
}

/// Why image campaigns can or cannot be planned in this run.
/// Why a campaign of this kind cannot be planned in this run. None: it can.
/// `reused` is a campaign the base run of an optimize already has: its pictures are copied, so it
/// needs no image model.
fn kind_unavailable(
    t: &MissionTools,
    ws: &Workspace,
    kind: CampaignKind,
    reused: bool,
) -> Option<&'static str> {
    if !kind.has_images() {
        return None;
    }
    if !t.settings.image_model && !reused {
        return Some("no image model in this run (set --image-provider and its API key)");
    }
    match kind {
        CampaignKind::AppInstalls if ws.input.apps.is_empty() => {
            Some("no app: set [app] store and id in business.toml")
        }
        CampaignKind::AppInstalls => None,
        _ if ws.input.logo.is_none() => Some("no logo: set [brand] logo in business.toml"),
        _ => None,
    }
}

/// True when an optimize run's base account has a campaign of this name and kind.
fn in_base_run(ws: &Workspace, name: &str, kind: CampaignKind) -> bool {
    ws.live.as_ref().is_some_and(|l| {
        l.baseline
            .campaigns
            .iter()
            .any(|c| c.kind == kind && normalize(&c.name) == normalize(name))
    })
}

/// Why Performance Max and Demand Gen cannot be planned. None: they can.
fn image_unavailable(t: &MissionTools, ws: &Workspace) -> Option<&'static str> {
    kind_unavailable(t, ws, CampaignKind::DemandGen, false)
}

fn availability(reason: Option<&str>) -> Value {
    match reason {
        None => json!({"available": true}),
        Some(reason) => json!({"available": false, "reason": reason}),
    }
}

/// In an optimize run without an image model, names the base run's campaigns of these kinds: they
/// stay plannable because their pictures are reused. `keep_existing` is left out when empty.
fn with_keep_existing(mut v: Value, ws: &Workspace, of_kind: fn(CampaignKind) -> bool) -> Value {
    if v["available"] == true {
        return v;
    }
    let names: Vec<&str> = ws.live.as_ref().map_or_else(Vec::new, |l| {
        l.baseline
            .campaigns
            .iter()
            .filter(|c| of_kind(c.kind))
            .map(|c| c.name.as_str())
            .collect()
    });
    if !names.is_empty() {
        v["keep_existing"] = json!(names);
    }
    v
}

fn image_availability(t: &MissionTools, ws: &Workspace) -> Value {
    availability(image_unavailable(t, ws))
}

async fn query_catalog(t: &MissionTools, a: QueryCatalogArgs) -> ToolOutput {
    let ws = t.ws.lock().await;
    let (category, needle) = (
        a.category.trim().to_lowercase(),
        a.contains.trim().to_lowercase(),
    );
    let matches = |c: &&crate::input::CatalogItem| {
        let cat_ok = category.is_empty() || c.category.to_lowercase() == category;
        let text_ok = needle.is_empty()
            || c.id.contains(&needle)
            || c.name.to_lowercase().contains(&needle)
            || c.aliases
                .iter()
                .any(|al| al.to_lowercase().contains(&needle));
        cat_ok && text_ok
    };
    let filtered: Vec<_> = ws.input.catalog.iter().filter(matches).collect();
    let limit = a.limit.clamp(1, 200);
    let items: Vec<_> = filtered.iter().skip(a.offset).take(limit).collect();

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for c in ws.input.catalog.iter().filter(|c| !c.category.is_empty()) {
        *counts.entry(c.category.as_str()).or_default() += 1;
    }
    let categories: Vec<_> = counts
        .into_iter()
        .map(|(name, count)| json!({"name": name, "count": count}))
        .collect();
    let summary = format!("query_catalog: {} of {} items", items.len(), filtered.len());
    ToolOutput::ok(
        json!({"total": filtered.len(), "offset": a.offset, "items": items, "categories": categories}),
        &[],
        summary,
    )
}

async fn set_brand_kit(t: &MissionTools, a: SetBrandKitArgs) -> ToolOutput {
    let mut guard = t.ws.lock().await;
    let ws: &mut Workspace = &mut guard;
    let kit = BrandKit {
        headlines: a.headlines,
        descriptions: a.descriptions,
        differentiators: a.differentiators,
    };
    let rules = Rules::new(&ws.input, t.settings.max_ad_groups);
    let mut issues = rules.brand_kit(&kit);
    issues.extend(rules.differentiators(&kit.differentiators));
    let (errors, warnings) = split(issues);
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("set_brand_kit: {} errors", errors.len()),
        );
    }
    let summary = format!(
        "brand kit: {} headlines, {} descriptions",
        kit.headlines.len(),
        kit.descriptions.len()
    );
    ws.account.brand_kit = Some(kit);
    if let Err(e) = t.persist(ws) {
        return e;
    }
    ToolOutput::ok(
        json!({"headlines": ws.account.brand_kit.as_ref().map(|k| k.headlines.len()), "descriptions": ws.account.brand_kit.as_ref().map(|k| k.descriptions.len())}),
        &warnings,
        summary,
    )
}

async fn set_account_plan(t: &MissionTools, a: SetAccountPlanArgs) -> ToolOutput {
    let mut guard = t.ws.lock().await;
    let ws: &mut Workspace = &mut guard;
    if ws.live.as_ref().is_some_and(|l| l.performance.plan_fixed) {
        return ToolOutput::fail(
            "FIXED",
            "the campaigns and ad groups of this run come from gaps.toml (--alongside): write the brand kit with set_brand_kit, then call finish",
        );
    }
    let rules = Rules::new(&ws.input, t.settings.max_ad_groups)
        .with_live(ws.live.is_some())
        .with_existing_only(
            ws.live
                .as_ref()
                .is_some_and(|l| l.performance.no_new_campaigns),
        );
    let mut issues = Vec::new();
    let campaigns: Vec<Campaign> = a
        .campaigns
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let reused = in_base_run(ws, &c.name, c.kind);
            let unavailable = kind_unavailable(t, ws, c.kind, reused);
            build_campaign(ws, &rules, c, i, unavailable, &mut issues)
        })
        .collect();
    check_slugs(&campaigns, &mut issues);
    if let Some(live) = &ws.live {
        check_live_groups(&campaigns, live, &mut issues);
        check_live_budgets(&campaigns, live, &ws.input, &mut issues);
        guardrails::check(&campaigns, live, &ws.input.guardrails, &mut issues);
        issues.extend(live.new_campaign_issues(&campaigns));
        issues.extend(live.scope_issues(&campaigns));
        issues.extend(live.alongside_issues(&campaigns));
        check_live_app_stores(&campaigns, live, &mut issues);
    }
    // `[campaigns] formats` is the advertiser's choice: E21 checks it, nothing else asks why.
    if ws.input.formats.is_empty() {
        if image_unavailable(t, ws).is_none() {
            check_image_choice(&campaigns, &mut issues);
        }
        if kind_unavailable(t, ws, CampaignKind::AppInstalls, false).is_none() {
            check_app_choice(&campaigns, &mut issues);
        }
    }
    let candidate = Account {
        brand_kit: ws.account.brand_kit.clone(),
        campaigns,
    };
    issues.extend(
        rules
            .account(&candidate, false)
            .into_iter()
            .filter(|i| i.path.starts_with("campaigns")),
    );
    let (errors, warnings) = split(issues);
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("set_account_plan: {} errors", errors.len()),
        );
    }
    let groups: usize = candidate
        .campaigns
        .iter()
        .map(|c| c.planned_ad_groups.len())
        .sum();
    let summary = format!(
        "plan: {} campaigns, {groups} ad groups",
        candidate.campaigns.len()
    );
    let overview: Vec<Value> = candidate
        .campaigns
        .iter()
        .map(|c| json!({"name": c.name, "slug": c.slug, "ad_groups": c.planned_ad_groups.len()}))
        .collect();
    ws.account.campaigns = candidate.campaigns;
    if let Err(e) = t.persist(ws) {
        return e;
    }
    ToolOutput::ok(json!({"campaigns": overview}), &warnings, summary)
}

fn bid_of(kind: PlanBidType, max_cpc: Option<Cents>) -> BidStrategy {
    match kind {
        PlanBidType::ManualCpc => BidStrategy::ManualCpc,
        PlanBidType::MaximizeClicks => BidStrategy::MaximizeClicks { max_cpc },
        PlanBidType::MaximizeConversions => BidStrategy::MaximizeConversions,
    }
}

/// The cap of a Search maximize_clicks campaign. A cap anywhere else is refused: Demand Gen and
/// the other formats take no CPC limit.
fn bid_cap(c: &PlanCampaign, path: &str, issues: &mut Vec<Issue>) -> Option<Cents> {
    let raw = c.bid_strategy.max_cpc?;
    let at = format!("{path}.bid_strategy.max_cpc");
    if c.kind != CampaignKind::Search || c.bid_strategy.kind != PlanBidType::MaximizeClicks {
        let msg = "max_cpc only applies to a search campaign with maximize_clicks";
        issues.push(Issue::error("UNSUPPORTED", at, msg));
        return None;
    }
    let cap = Cents::from_f64(raw);
    if cap.is_none() {
        let msg = format!("{raw} must be greater than 0 with at most 2 decimals");
        issues.push(Issue::error("E11", at, msg));
    }
    cap
}

fn check_kind(
    c: &PlanCampaign,
    path: &str,
    images_unavailable: Option<&str>,
    issues: &mut Vec<Issue>,
) {
    if c.kind == CampaignKind::Search && c.bid_strategy.kind == PlanBidType::MaximizeConversions {
        let msg = "search campaigns take manual_cpc or maximize_clicks, not maximize_conversions";
        issues.push(Issue::error(
            "UNSUPPORTED",
            format!("{path}.bid_strategy.type"),
            msg,
        ));
    }
    if let (true, Some(reason)) = (c.kind.has_images(), images_unavailable) {
        let msg = format!("{} campaigns are not available: {reason}", c.kind.label());
        issues.push(Issue::error("UNSUPPORTED", format!("{path}.kind"), msg));
    }
}

fn build_campaign(
    ws: &Workspace,
    rules: &Rules,
    c: PlanCampaign,
    i: usize,
    images_unavailable: Option<&str>,
    issues: &mut Vec<Issue>,
) -> Campaign {
    let path = format!("campaigns[{i}]");
    let daily_budget = Cents::from_f64(c.daily_budget).unwrap_or_else(|| {
        let msg = format!(
            "{} must be greater than 0 with at most 2 decimals",
            c.daily_budget
        );
        issues.push(Issue::error("E06", format!("{path}.daily_budget"), msg));
        Cents(0)
    });
    check_kind(&c, &path, images_unavailable, issues);
    let max_cpc = bid_cap(&c, &path, issues);
    let slug = slugify(&c.name);
    if slug.is_empty() {
        issues.push(Issue::error(
            "E12",
            format!("{path}.name"),
            "name needs letters or digits",
        ));
    }
    if c.ad_groups.is_empty() {
        issues.push(Issue::error(
            "E12",
            format!("{path}.ad_groups"),
            "campaign has no planned ad groups",
        ));
    }
    let app_store = app_store_of(ws, &c);
    let planned = plan_ad_groups(ws, rules, &c, app_store, &path, issues);
    let negatives = match c.kind {
        CampaignKind::Search => ws.input.campaign_negatives.clone(),
        _ => Vec::new(),
    };
    Campaign {
        app_store,
        kind: c.kind,
        asset_groups: Vec::new(),
        name: c.name,
        slug,
        intent: c.intent,
        daily_budget,
        bid_strategy: bid_of(c.bid_strategy.kind, max_cpc),
        rationale: c.rationale,
        planned_ad_groups: planned,
        ad_groups: Vec::new(),
        negatives,
        assets: None,
    }
}

/// The store an App campaign promotes. `auto` is the store of the only app, so a business with
/// one app never names it. With two apps `auto` stays empty and E24 asks for the store.
fn app_store_of(ws: &Workspace, c: &PlanCampaign) -> Option<AppStore> {
    if c.kind != CampaignKind::AppInstalls {
        return None;
    }
    match c.app_store {
        PlanStore::GooglePlay => Some(AppStore::GooglePlay),
        PlanStore::AppStore => Some(AppStore::AppStore),
        PlanStore::Auto => ws.input.app_for(None).map(|a| a.store),
    }
}

fn plan_ad_groups(
    ws: &Workspace,
    rules: &Rules,
    c: &PlanCampaign,
    app_store: Option<AppStore>,
    path: &str,
    issues: &mut Vec<Issue>,
) -> Vec<PlannedAdGroup> {
    let mut seen = std::collections::BTreeSet::new();
    // Set only with `lock_final_urls` on a live run: where the URLs the groups run with come from.
    let lock = guardrails::locked_live(ws.live.as_ref(), &ws.input.guardrails);
    let kind = c.kind;
    c.ad_groups
        .iter()
        .enumerate()
        .map(|(j, g)| {
            let at = format!("{path}.ad_groups[{j}]");
            if !seen.insert(crate::google::normalize(&g.name)) {
                issues.push(Issue::error(
                    "E12",
                    format!("{at}.name"),
                    format!("duplicate planned ad group '{}'", g.name),
                ));
            }
            for id in g
                .entity_ids
                .iter()
                .filter(|id| !ws.input.catalog.iter().any(|c| &c.id == *id))
            {
                issues.push(Issue::error(
                    "E12",
                    format!("{at}.entity_ids"),
                    format!("unknown catalog id '{id}'"),
                ));
            }
            PlannedAdGroup {
                name: g.name.clone(),
                theme: g.theme.clone(),
                entity_ids: g.entity_ids.clone(),
                final_url: match (kind, ws.input.app_for(app_store)) {
                    // App ads link to the store page: the site and the focus do not apply.
                    (CampaignKind::AppInstalls, Some(app)) => app.store_url(),
                    _ => {
                        let locked = lock.and_then(|l| guardrails::locked_url(l, &c.name, &g.name));
                        // Like every guardrail, final_url_set only applies to a live run.
                        let forced = ws
                            .live
                            .as_ref()
                            .and_then(|_| ws.input.guardrails.forced_page(&c.name, &g.name))
                            .map(|page| (c.name.as_str(), page));
                        resolve_url(ws, rules, g, (locked, forced), &at, issues)
                    }
                },
            }
        })
        .collect()
}

/// The final URL of a planned group. `locked` is the URL the group runs with in the account under
/// `guardrails.lock_final_urls`: the group keeps it as written, and a plan that names another
/// page is E43 unless `guardrails.final_url_allow` lists it. `forced` is the page
/// `guardrails.final_url_set` names for the group: it comes first and wins over both.
fn resolve_url(
    ws: &Workspace,
    rules: &Rules,
    g: &PlanAdGroup,
    (locked, forced): (Option<&str>, Option<(&str, &str)>),
    at: &str,
    issues: &mut Vec<Issue>,
) -> String {
    if let Some((campaign, page)) = forced {
        return forced_final_url(rules, g, (campaign, page), at, issues);
    }
    if let Some(ran) = locked {
        return locked_final_url(rules, &ws.input.guardrails, g, ran, at, issues);
    }
    if !g.final_url.trim().is_empty() {
        rules.focus_url(issues, &format!("{at}.final_url"), &g.final_url);
        if !rules.url_allowed(&g.final_url) {
            issues.push(Issue::error(
                "E07",
                format!("{at}.final_url"),
                format!("URL not allowed: {}", g.final_url),
            ));
        }
        return g.final_url.clone();
    }
    let single = match g.entity_ids.as_slice() {
        [id] => ws
            .input
            .catalog
            .iter()
            .find(|c| &c.id == id)
            .map(|c| c.url.clone()),
        _ => None,
    };
    let url = single
        .or_else(|| {
            ws.input
                .focus
                .as_ref()
                .and_then(|f| f.urls.first().cloned())
        })
        .unwrap_or_else(|| ws.input.business.url.clone());
    rules.focus_url(issues, &format!("{at}.final_url"), &url);
    url
}

/// E46: a group named in `guardrails.final_url_set` ends on that page. An empty `final_url` or
/// the same page stores the entry as written, any other page is refused. The page still has to
/// pass E07 and the focus.
fn forced_final_url(
    rules: &Rules,
    g: &PlanAdGroup,
    (campaign, page): (&str, &str),
    at: &str,
    issues: &mut Vec<Issue>,
) -> String {
    let path = format!("{at}.final_url");
    let asked = g.final_url.trim();
    if !asked.is_empty() && page_key(asked) != page_key(page) {
        let name = format!("{campaign} / {}", g.name);
        issues.push(guardrails::forced_issue(&name, page, asked, &path));
    }
    rules.focus_url(issues, &path, page);
    if !rules.url_allowed(page) {
        let msg = format!("URL not allowed: {page}");
        issues.push(Issue::error("E07", &path, msg));
    }
    page.to_string()
}

/// E43: with the URLs locked, a group that runs keeps its final URL. An empty `final_url` or the
/// same page keeps the text it runs with. A page of `guardrails.final_url_allow` is the one way to
/// move, and the entry is the URL as written there. Either way the page still has to pass E07 and
/// the focus: the lock does not open a page the account no longer allows.
fn locked_final_url(
    rules: &Rules,
    guardrails: &Guardrails,
    g: &PlanAdGroup,
    ran: &str,
    at: &str,
    issues: &mut Vec<Issue>,
) -> String {
    let path = format!("{at}.final_url");
    let asked = g.final_url.trim();
    let moved = !asked.is_empty() && page_key(asked) != page_key(ran);
    let url = match (moved, guardrails.allowed_page(asked)) {
        (false, _) => ran,
        (true, Some(page)) => page,
        (true, None) => {
            let mut msg = format!(
                "'{}' runs on {ran} and guardrails.lock_final_urls keeps it: leave final_url empty or write {ran}",
                g.name
            );
            if !guardrails.final_url_allow.is_empty() {
                let pages = guardrails.final_url_allow.join(", ");
                msg.push_str(&format!(
                    ", or move it to a page in guardrails.final_url_allow: {pages}"
                ));
            }
            issues.push(Issue::error("E43", &path, msg));
            return ran.to_string();
        }
    };
    rules.focus_url(issues, &path, url);
    if !rules.url_allowed(url) {
        let msg = format!("URL not allowed: {url}");
        issues.push(Issue::error("E07", &path, msg));
    }
    url.to_string()
}

/// The marker a rationale carries when the plan skips image campaigns that were available.
const NO_IMAGE: &str = "No image campaign:";

/// With images available, the plan has an image campaign or says why not, so the choice is visible.
fn check_image_choice(campaigns: &[Campaign], issues: &mut Vec<Issue>) {
    let has_image = campaigns.iter().any(|c| c.kind.has_images());
    let explained = campaigns.iter().any(|c| c.rationale.contains(NO_IMAGE));
    if !has_image && !explained && !campaigns.is_empty() {
        let msg = format!(
            "image campaigns are available: plan one, or start a rationale with '{NO_IMAGE} <reason>'"
        );
        issues.push(Issue::error("NO_IMAGE_REASON", "campaigns", msg));
    }
}

/// The marker a rationale carries when the plan skips the app it could advertise.
const NO_APP: &str = "No app campaign:";

/// With the app available, the plan has an App campaign or says why not. An image campaign that
/// asks people to install the app does worse than an App campaign, which optimizes for installs.
fn check_app_choice(campaigns: &[Campaign], issues: &mut Vec<Issue>) {
    let has_app = campaigns
        .iter()
        .any(|c| c.kind == CampaignKind::AppInstalls);
    let explained = campaigns.iter().any(|c| c.rationale.contains(NO_APP));
    if !has_app && !explained && !campaigns.is_empty() {
        let msg = format!(
            "the app is available: plan an app_installs campaign, or start a rationale with '{NO_APP} <reason>'"
        );
        issues.push(Issue::error("NO_APP_REASON", "campaigns", msg));
    }
}

/// E25: a group that had impressions keeps its name in a campaign that continues. Editor matches
/// by name, so a new name is a new group, and Google measures Quality Score per keyword from its
/// past impressions: the keywords of a new group start without that data. On a live account the
/// plan renamed every group of the catalog campaign after 3 days of data.
fn check_live_groups(campaigns: &[Campaign], live: &Live, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        let Some(perf) = live.performance.campaign(&c.name) else {
            continue;
        };
        let rationale = normalize(&c.rationale);
        let dropped = perf
            .ad_groups
            .iter()
            .filter(|g| live.performance.scope.group_in(&c.name, &g.name))
            .filter(|g| had_impressions(g))
            .filter(|g| {
                !c.planned_ad_groups
                    .iter()
                    .any(|p| normalize(&p.name) == normalize(&g.name))
            });
        for g in dropped {
            if rationale.contains(&normalize(&format!("drop {}:", g.name))) {
                continue;
            }
            let msg = format!(
                "'{0}' had impressions in Google Ads and is not in the plan: keep its name, or add a line `Drop {0}: <reason>` to the rationale (a renamed group comes in as a new one, its keywords without Quality Score data)",
                g.name
            );
            issues.push(Issue::error(
                "E25",
                format!("campaigns[{i}].ad_groups"),
                msg,
            ));
        }
    }
}

/// E31: Google Ads does not let an App campaign change the app it promotes. A live App campaign
/// keeps its store, and the other store comes in as a new campaign with its own name.
fn check_live_app_stores(campaigns: &[Campaign], live: &Live, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        let (CampaignKind::AppInstalls, Some(now)) = (c.kind, c.app_store) else {
            continue;
        };
        let ran = live
            .baseline
            .campaigns
            .iter()
            .find(|o| normalize(&o.name) == normalize(&c.name))
            .and_then(|o| o.app_store);
        let Some(ran) = ran.filter(|r| *r != now) else {
            continue;
        };
        let msg = format!(
            "'{}' runs on {} in Google Ads and a campaign cannot change its app: keep it on {}, and plan {} as a new campaign with another name",
            c.name,
            ran.key(),
            ran.key(),
            now.key()
        );
        issues.push(Issue::error(
            "E31",
            format!("campaigns[{i}].app_store"),
            msg,
        ));
    }
}

/// E27: a campaign that is stalled or spends without conversions gets no more budget than it
/// ran with. A campaign of `lock_budget` whose budget is known, or that the table form holds at a
/// value, is left to E44, because both limits could not hold at once. A list entry with no known
/// budget has no E44, so it keeps E27. On a live
/// account the plan kept 50 a day on a Demand Gen with no ads for 15 days and grew Search clicks
/// nobody could measure, while the App campaign converted at its budget limit.
fn check_live_budgets(campaigns: &[Campaign], live: &Live, input: &Input, issues: &mut Vec<Issue>) {
    for (i, c) in campaigns.iter().enumerate() {
        // A campaign kept only for its groups keeps its budget (E47), whatever it spends.
        if live.performance.scope.group_only(&c.name) {
            continue;
        }
        let Some((why, limit)) =
            super::live::enforced_cap(live, &input.budget, &input.guardrails, &c.name)
        else {
            continue;
        };
        if c.daily_budget > limit {
            let msg = format!(
                "'{}' is {why}: keep its daily budget at {} or lower, and give the rest to a campaign that converts",
                c.name,
                cents_to_f64(limit)
            );
            issues.push(Issue::error(
                "E27",
                format!("campaigns[{i}].daily_budget"),
                msg,
            ));
        }
    }
}

fn had_impressions(g: &AdGroupPerf) -> bool {
    g.keywords.iter().any(|k| k.metrics.impressions > 0)
        || g.search_terms.iter().any(|t| t.metrics.impressions > 0)
        || g.assets.iter().any(|a| a.impressions > 0)
}

fn check_slugs(campaigns: &[Campaign], issues: &mut Vec<Issue>) {
    let mut seen = std::collections::BTreeSet::new();
    for (i, c) in campaigns.iter().enumerate() {
        if !c.slug.is_empty() && !seen.insert(c.slug.clone()) {
            issues.push(Issue::error(
                "E12",
                format!("campaigns[{i}].name"),
                format!("name '{}' collides with another campaign", c.name),
            ));
        }
    }
}

async fn finish(t: &MissionTools) -> ToolOutput {
    let ws = t.ws.lock().await;
    let mut errors = Vec::new();
    if ws.account.brand_kit.is_none() {
        errors.push(Issue::error("E12", "brand_kit", "brand kit is not set"));
    }
    if ws.account.campaigns.is_empty() {
        errors.push(Issue::error("E12", "campaigns", "account plan is not set"));
    }
    if !errors.is_empty() {
        return ToolOutput::fail_issues(&errors, &[], "finish: plan incomplete");
    }
    t.mark_finished();
    ToolOutput::ok(
        json!({"campaigns": ws.account.campaigns.len()}),
        &[],
        "plan finished",
    )
}
