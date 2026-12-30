use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    MissionTools, ToolOutput, ToolSpec,
    output::{cents_to_f64, parse_args, split},
    rules_summary,
    schema::schema_for,
};
use crate::{
    google::{
        AdGroup, Assets, BrandKit, Campaign, CampaignKind, Cents, Intent, Issue, Keyword,
        KeywordSpec, MAX_DESCRIPTIONS, MAX_HEADLINES, MIN_SPECIFIC_DESCRIPTIONS,
        MIN_SPECIFIC_HEADLINES, MatchType, Pin, Rsa, Rules, Sitelink, Snippet, SnippetHeader,
        expand_keywords, fold_accents, merge_rsa, normalize, variant_themes, with_required,
    },
    workspace::Workspace,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpsertAdGroupArgs {
    /// Name of a planned ad group of this campaign.
    name: String,
    /// Default max CPC in currency units, at most 2 decimals.
    default_cpc: f64,
    #[serde(default)]
    cpc_rationale: String,
    keywords: KeywordsArg,
    /// Ad group level negatives.
    #[serde(default)]
    negatives: Vec<KwArg>,
    rsa: RsaArg,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct KeywordsArg {
    /// 1 to 6 ways people write the name, the most searched first: it is the main keyword and
    /// the first headline. mads builds the keyword list from variants x modifiers.
    variants: Vec<String>,
    /// 0 to 10 intent words appended to each variant.
    #[serde(default)]
    modifiers: Vec<String>,
    /// Also add every variant as exact match.
    #[serde(default = "yes")]
    exact_heads: bool,
    /// 0 to 20 explicit keywords added as they are.
    #[serde(default)]
    extra: Vec<KwArg>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct KwArg {
    text: String,
    #[serde(rename = "match")]
    match_type: MatchType,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RsaArg {
    /// 3 to 10 headlines of at most 30 characters specific to this ad group. The first is the
    /// main keyword (`keywords.variants[0]`).
    headlines: Vec<String>,
    /// 1 to 2 descriptions of at most 90 characters specific to this ad group.
    descriptions: Vec<String>,
    /// Display path, at most 15 characters. Empty for none.
    #[serde(default)]
    path1: String,
    #[serde(default)]
    path2: String,
    /// Headlines of the ad this ad group has now, kept word for word. Added after `headlines`.
    /// Each must be a text of the current ad.
    #[serde(default)]
    keep_headlines: Vec<String>,
    /// Descriptions of the current ad kept word for word. Added after `descriptions`.
    #[serde(default)]
    keep_descriptions: Vec<String>,
    /// Headlines Google must show at a position, 1 to 3. The text must be one of this ad group's own.
    #[serde(default)]
    headline_pins: Vec<PinArg>,
    /// Descriptions Google must show at a position, 1 or 2.
    #[serde(default)]
    description_pins: Vec<PinArg>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PinArg {
    text: String,
    position: u8,
}

/// Own texts first, then the kept ones any of the current ads really has, once each. A kept text the
/// current ad does not have is `E39`.
fn with_kept(
    own: Vec<String>,
    keep: Vec<String>,
    current: &[&[String]],
    path: &str,
    issues: &mut Vec<Issue>,
) -> Vec<String> {
    let mut out = own;
    for (i, k) in keep.into_iter().enumerate() {
        let key = normalize(&k);
        let Some(old) = current
            .iter()
            .flat_map(|l| l.iter())
            .find(|c| normalize(c) == key)
        else {
            let msg =
                format!("'{k}' is not a text of the current ad: write it in the list instead");
            issues.push(Issue::error("E39", format!("rsa.{path}[{i}]"), msg));
            continue;
        };
        if !out.iter().any(|t| normalize(t) == key) {
            out.push(old.clone());
        }
    }
    out
}

/// The keywords a group of `mads generate --alongside` always has: what people searched for its
/// product as phrase (`Performance.seeds`), then the ones with most clicks as exact
/// (`Performance.exact_seeds`).
fn seeds_of(ws: &Workspace, entity_ids: &[String]) -> Vec<Keyword> {
    let Some(live) = &ws.live else {
        return Vec::new();
    };
    let p = &live.performance;
    let of = |map: &'_ std::collections::BTreeMap<String, Vec<String>>, match_type: MatchType| {
        entity_ids
            .iter()
            .filter_map(|id| map.get(id))
            .flatten()
            .map(|text| Keyword {
                text: text.clone(),
                match_type,
            })
            .collect::<Vec<_>>()
    };
    let mut out = of(&p.seeds, MatchType::Phrase);
    out.extend(of(&p.exact_seeds, MatchType::Exact));
    out
}

/// Each seed the group does not have yet with its match type, after the ones the agent wrote.
/// Accents do not count (`fold_accents`): the agent's `carménère` is the seed `carmenere`, one
/// search for Google, so its spelling stays alone. Returns how many it added.
fn with_seeds(keywords: &mut Vec<Keyword>, seeds: &[Keyword]) -> usize {
    let before = keywords.len();
    for seed in seeds {
        let key = fold_accents(&seed.text);
        let has = keywords
            .iter()
            .any(|k| k.match_type == seed.match_type && fold_accents(&k.text) == key);
        if !has {
            keywords.push(seed.clone());
        }
    }
    keywords.len() - before
}

/// E13 on the keyword count says how many keywords the seeds took, so the agent writes fewer.
fn note_seeds(issues: &mut [Issue], at: &str, added: usize) {
    if added == 0 {
        return;
    }
    for i in issues
        .iter_mut()
        .filter(|i| i.code == "E13" && i.path == at)
    {
        i.message = format!(
            "{}: {added} of them are the seeds of gaps.toml that mads adds to this group (as phrase, and as exact for the searches with the most clicks), so write fewer keywords",
            i.message
        );
    }
}

fn pins(args: Vec<PinArg>) -> Vec<Pin> {
    args.into_iter()
        .map(|p| Pin {
            text: p.text,
            position: p.position,
        })
        .collect()
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetCampaignNegativesArgs {
    /// Replaces the campaign level negative list.
    negatives: Vec<KwArg>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetAssetsArgs {
    /// 2 to 8 sitelinks. URLs must be business pages or catalog URLs.
    sitelinks: Vec<SitelinkArg>,
    /// 2 to 10 callouts of at most 25 characters.
    callouts: Vec<String>,
    /// 0 to 2 structured snippets.
    #[serde(default)]
    snippets: Vec<SnippetArg>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SitelinkArg {
    /// At most 25 characters.
    text: String,
    /// At most 35 characters. Give both descriptions or none.
    #[serde(default)]
    description1: String,
    #[serde(default)]
    description2: String,
    url: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SnippetArg {
    header: SnippetHeader,
    /// 3 to 10 values of at most 25 characters.
    values: Vec<String>,
}

pub fn specs() -> Vec<ToolSpec> {
    let spec = |name: &str, description: &str, input_schema: Value| ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema,
    };
    vec![
        spec(
            "get_brief",
            "Everything about this campaign: plan, brand kit, business, catalog rows, what is already built and the rules. Call this first.",
            schema_for::<Empty>(),
        ),
        spec(
            "upsert_ad_group",
            "Create or replace one planned ad group: keyword spec (expanded by mads), negatives, CPC and the ad group specific ad texts. rsa.keep_* holds texts of the current ad word for word, rsa.*_pins holds a text at a position.",
            schema_for::<UpsertAdGroupArgs>(),
        ),
        spec(
            "set_campaign_negatives",
            "Replace the campaign level negative keywords shared by all its ad groups.",
            schema_for::<SetCampaignNegativesArgs>(),
        ),
        spec(
            "set_assets",
            "Set sitelinks, callouts and structured snippets for this campaign.",
            schema_for::<SetAssetsArgs>(),
        ),
        spec(
            "validate",
            "Validate the campaign as it is now and list errors and warnings. Changes nothing.",
            schema_for::<Empty>(),
        ),
        spec(
            "finish",
            "Finish the campaign mission. Needs every planned ad group, assets and zero errors.",
            schema_for::<Empty>(),
        ),
    ]
}

pub async fn call(t: &MissionTools, slug: &str, name: &str, args: Value) -> ToolOutput {
    match name {
        "get_brief" => get_brief(t, slug).await,
        "upsert_ad_group" => match parse_args(args) {
            Ok(a) => upsert_ad_group(t, slug, a).await,
            Err(e) => e,
        },
        "set_campaign_negatives" => match parse_args(args) {
            Ok(a) => set_campaign_negatives(t, slug, a).await,
            Err(e) => e,
        },
        "set_assets" => match parse_args(args) {
            Ok(a) => set_assets(t, slug, a).await,
            Err(e) => e,
        },
        "validate" => validate(t, slug).await,
        "finish" => finish(t, slug).await,
        _ => ToolOutput::fail("UNKNOWN_TOOL", name),
    }
}

pub(super) fn campaign_index(ws: &Workspace, slug: &str) -> Option<usize> {
    ws.account.campaigns.iter().position(|c| c.slug == slug)
}

fn keywords(args: Vec<KwArg>) -> Vec<Keyword> {
    args.into_iter()
        .map(|k| Keyword {
            text: k.text,
            match_type: k.match_type,
        })
        .collect()
}

pub(super) fn not_found(slug: &str) -> ToolOutput {
    ToolOutput::fail("NOT_FOUND", format!("campaign '{slug}' no longer exists"))
}

/// How many specific texts each ad group writes so that the brand kit completes its ad to 15
/// headlines and 4 descriptions (`E34`), never under the specific minimums.
fn rsa_needed(kit: &BrandKit) -> Value {
    let need = |total: usize, kit: usize, min: usize| total.saturating_sub(kit).max(min);
    json!({
        "specific_headlines": need(MAX_HEADLINES, kit.headlines.len(), MIN_SPECIFIC_HEADLINES),
        "specific_descriptions":
            need(MAX_DESCRIPTIONS, kit.descriptions.len(), MIN_SPECIFIC_DESCRIPTIONS),
    })
}

async fn get_brief(t: &MissionTools, slug: &str) -> ToolOutput {
    let ws = t.ws.lock().await;
    let Some(i) = campaign_index(&ws, slug) else {
        return not_found(slug);
    };
    let c = &ws.account.campaigns[i];
    let wanted: Vec<&String> = c
        .planned_ad_groups
        .iter()
        .flat_map(|g| &g.entity_ids)
        .collect();
    let entities: Vec<_> = ws
        .input
        .catalog
        .iter()
        .filter(|e| wanted.contains(&&e.id))
        .collect();
    let built: Vec<Value> = c
        .ad_groups
        .iter()
        .map(|g| json!({"name": g.name, "keywords": g.keywords.len(), "negatives": g.negatives.len(), "default_cpc": cents_to_f64(g.default_cpc)}))
        .collect();
    let mut result = json!({
        "campaign": {
            "name": c.name, "slug": c.slug, "intent": c.intent,
            "daily_budget": cents_to_f64(c.daily_budget),
            "bid_strategy": c.bid_strategy, "rationale": c.rationale,
            "planned_ad_groups": c.planned_ad_groups,
        },
        "brand_kit": ws.account.brand_kit,
        "rsa_needed": ws.account.brand_kit.as_ref().map(rsa_needed),
        "business": ws.input.business,
        "focus": ws.input.focus,
        "budget": {"currency": ws.input.budget.currency, "max_cpc": ws.input.budget.max_cpc.map(cents_to_f64)},
        "entities": entities,
        "built_ad_groups": built,
        "campaign_negatives": c.negatives,
        "assets_set": c.assets.is_some(),
        "rules": rules_summary(&t.settings),
    });
    if c.kind == CampaignKind::Search && !ws.input.campaign_negatives.is_empty() {
        result["required_negatives"] = json!(ws.input.campaign_negatives);
    }
    if ws.input.strategy.is_some() {
        result["strategy"] = super::brief_strategy(&ws.input, c);
    }
    if ws
        .live
        .as_ref()
        .is_some_and(|l| l.performance.scope.group_only(&c.name))
    {
        result["group_only"] = json!(
            "this campaign is in the run only for its planned ad groups: skip set_campaign_negatives and set_assets, E47 refuses them"
        );
    }
    if let Some(live) = &ws.live {
        let (ran, performance) = super::live::brief_view(live, &c.name, &ws.input.guardrails);
        result["live"] = ran;
        result["performance"] = performance;
        result["live_detail"] = json!(super::live::DETAIL_HINT);
    }
    ToolOutput::ok(result, &[], format!("get_brief {}", c.name))
}

fn count_issue(out: &mut Vec<Issue>, path: &str, n: usize, min: usize, max: usize) {
    if n < min || n > max {
        out.push(Issue::error(
            "E13",
            path,
            format!("{n} found, expected {min} to {max}"),
        ));
    }
}

fn build_ad_group(
    a: UpsertAdGroupArgs,
    planned_name: &str,
    final_url: &str,
    intent: Intent,
    current: &[&Rsa],
    issues: &mut Vec<Issue>,
) -> AdGroup {
    count_issue(issues, "keywords.variants", a.keywords.variants.len(), 1, 6);
    count_issue(
        issues,
        "keywords.modifiers",
        a.keywords.modifiers.len(),
        0,
        10,
    );
    count_issue(issues, "keywords.extra", a.keywords.extra.len(), 0, 20);
    variant_themes(issues, "keywords.variants", &a.keywords.variants);
    let default_cpc = Cents::from_f64(a.default_cpc).unwrap_or_else(|| {
        issues.push(Issue::error(
            "E11",
            "default_cpc",
            "CPC must be greater than 0 with at most 2 decimals",
        ));
        Cents(0)
    });
    let spec = KeywordSpec {
        variants: a.keywords.variants,
        modifiers: a.keywords.modifiers,
        exact_heads: a.keywords.exact_heads,
        one_word_phrase: intent == Intent::Brand,
        extra: keywords(a.keywords.extra),
    };
    let path = |p: String| Some(p.trim().to_string()).filter(|p| !p.is_empty());
    let main_keyword = spec
        .variants
        .first()
        .map(|v| v.trim().to_string())
        .unwrap_or_default();
    let old_h: Vec<&[String]> = current.iter().map(|r| &r.headlines[..]).collect();
    let old_d: Vec<&[String]> = current.iter().map(|r| &r.descriptions[..]).collect();
    let headlines = with_kept(
        a.rsa.headlines,
        a.rsa.keep_headlines,
        &old_h,
        "keep_headlines",
        issues,
    );
    let descriptions = with_kept(
        a.rsa.descriptions,
        a.rsa.keep_descriptions,
        &old_d,
        "keep_descriptions",
        issues,
    );
    AdGroup {
        name: planned_name.to_string(),
        main_keyword,
        default_cpc,
        cpc_rationale: a.cpc_rationale,
        final_url: final_url.to_string(),
        keywords: expand_keywords(&spec),
        negatives: keywords(a.negatives),
        rsa: Rsa {
            headlines,
            descriptions,
            path1: path(a.rsa.path1),
            path2: path(a.rsa.path2),
            headline_pins: pins(a.rsa.headline_pins),
            description_pins: pins(a.rsa.description_pins),
            // A group the agent writes always merges with the current account kit.
            kit: None,
        },
    }
}

async fn upsert_ad_group(t: &MissionTools, slug: &str, a: UpsertAdGroupArgs) -> ToolOutput {
    let mut guard = t.ws.lock().await;
    let ws: &mut Workspace = &mut guard;
    let Some(ci) = campaign_index(ws, slug) else {
        return not_found(slug);
    };
    let campaign = &ws.account.campaigns[ci];
    let Some(planned) = campaign
        .planned_ad_groups
        .iter()
        .find(|p| normalize(&p.name) == normalize(&a.name))
    else {
        let msg = format!("'{}' is not a planned ad group of this campaign", a.name);
        return ToolOutput::fail_issues(
            &[Issue::error("E12", "name", msg)],
            &[],
            "upsert_ad_group: not planned",
        );
    };
    if let Some(live) = &ws.live
        && let Some(refused) = super::live::detail_first(t, live, &campaign.name, &planned.name)
    {
        return refused;
    }
    let mut issues = Vec::new();
    let (name, url) = (planned.name.clone(), planned.final_url.clone());
    let seeds = seeds_of(ws, &planned.entity_ids);
    let kept: Vec<String> = a
        .rsa
        .keep_headlines
        .iter()
        .chain(&a.rsa.keep_descriptions)
        .cloned()
        .collect();
    // Where a keep_* text comes from: the ad this mission built and the one that ran. A text a
    // first upsert dropped can still be kept by a second.
    let built = campaign
        .ad_groups
        .iter()
        .find(|g| normalize(&g.name) == normalize(&name))
        .map(|g| &g.rsa);
    let ran = ws
        .live
        .as_ref()
        .and_then(|live| super::live::ran_rsa(live, &campaign.name, &name));
    let current: Vec<&Rsa> = built.into_iter().chain(ran).collect();
    let mut ad_group = build_ad_group(a, &name, &url, campaign.intent, &current, &mut issues);
    let added = with_seeds(&mut ad_group.keywords, &seeds);
    issues.extend(super::live::pin_floor(
        ws.live.as_ref(),
        &campaign.name,
        &name,
        &ad_group.rsa,
    ));
    if let Some(live) = &ws.live {
        issues.extend(super::guardrails::forced_url_issue(
            &ws.input.guardrails,
            &campaign.name,
            &name,
            &url,
            "final_url",
        ));
        issues.extend(super::live::guard_ran_group(
            live,
            &campaign.name,
            &mut ad_group,
            &kept,
        ));
    }

    let mut candidate = campaign.clone();
    candidate
        .ad_groups
        .retain(|g| normalize(&g.name) != normalize(&name));
    candidate.ad_groups.push(ad_group);
    let order = |g: &AdGroup| {
        candidate
            .planned_ad_groups
            .iter()
            .position(|p| p.name == g.name)
    };
    let mut sorted = candidate.ad_groups.clone();
    sorted.sort_by_key(order);
    candidate.ad_groups = sorted;
    let gi = candidate
        .ad_groups
        .iter()
        .position(|g| g.name == name)
        .unwrap_or(0);

    let rules = Rules::new(&ws.input, t.settings.max_ad_groups);
    issues.extend(group_issues(ws, &rules, &candidate, gi, added));
    let (errors, warnings) = split(issues);
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("upsert_ad_group {name}: {} errors", errors.len()),
        );
    }

    let g = &candidate.ad_groups[gi];
    let merged = ws.account.brand_kit.as_ref().map(|k| merge_rsa(&g.rsa, k));
    let (h, d) = merged.map_or((g.rsa.headlines.len(), g.rsa.descriptions.len()), |m| {
        (m.headlines.len(), m.descriptions.len())
    });
    let summary = format!(
        "{name}: {} kw, {} neg, rsa {h}/{d}",
        g.keywords.len(),
        g.negatives.len()
    );
    let result = json!({"ad_group": name, "keywords": g.keywords.len(), "negatives": g.negatives.len(), "merged_headlines": h, "merged_descriptions": d});
    ws.account.campaigns[ci] = candidate;
    if let Err(e) = t.persist(ws) {
        return e;
    }
    ToolOutput::ok(result, &warnings, summary)
}

/// The rules' issues on ad group `gi` of `candidate`, `E52` in an `--alongside` run, and the
/// `E13` note on how many keywords the seeds of `gaps.toml` took (`added`).
fn group_issues(
    ws: &Workspace,
    rules: &Rules,
    candidate: &Campaign,
    gi: usize,
    added: usize,
) -> Vec<Issue> {
    let prefix = format!("campaign.ad_groups[{gi}]");
    let found = rules.campaign(candidate, ws.account.brand_kit.as_ref(), false, "campaign");
    let mut issues: Vec<Issue> = found
        .into_iter()
        .filter(|i| i.path.starts_with(&prefix))
        .collect();
    if let (Some(live), Some(g)) = (&ws.live, candidate.ad_groups.get(gi)) {
        issues.extend(live.group_keyword_issues(&candidate.name, g, &prefix));
    }
    note_seeds(&mut issues, &format!("{prefix}.keywords"), added);
    issues
}

/// E47: a campaign that is in the run only for some groups (`--only-group`) is not written at the
/// campaign level, so nothing the campaign itself holds can change.
fn group_only_refusal(ws: &Workspace, ci: usize, what: &str, tool: &str) -> Option<ToolOutput> {
    let name = &ws.account.campaigns[ci].name;
    let live = ws.live.as_ref()?;
    if !live.performance.scope.group_only(name) {
        return None;
    }
    let msg = format!(
        "'{name}' is in this run only for its groups (--only-group): its campaign {what} are outside the scope and the import leaves them as they are"
    );
    let issue = Issue::error("E47", format!("campaign.{what}"), msg);
    Some(ToolOutput::fail_issues(
        &[issue],
        &[],
        format!("{tool}: 1 error"),
    ))
}

async fn set_campaign_negatives(
    t: &MissionTools,
    slug: &str,
    a: SetCampaignNegativesArgs,
) -> ToolOutput {
    let mut guard = t.ws.lock().await;
    let ws: &mut Workspace = &mut guard;
    let Some(ci) = campaign_index(ws, slug) else {
        return not_found(slug);
    };
    if let Some(refused) = group_only_refusal(ws, ci, "negatives", "set_campaign_negatives") {
        return refused;
    }
    let mut candidate = ws.account.campaigns[ci].clone();
    candidate.negatives = keywords(a.negatives);
    if candidate.kind == CampaignKind::Search {
        candidate.negatives = with_required(candidate.negatives, &ws.input.campaign_negatives);
    }
    let rules = Rules::new(&ws.input, t.settings.max_ad_groups);
    let found = rules.campaign(&candidate, ws.account.brand_kit.as_ref(), false, "campaign");
    let relevant = found
        .into_iter()
        .filter(|i| i.path.starts_with("campaign.negatives") || i.code == "E09")
        .collect();
    let (errors, warnings) = split(relevant);
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("set_campaign_negatives: {} errors", errors.len()),
        );
    }
    let n = candidate.negatives.len();
    ws.account.campaigns[ci] = candidate;
    if let Err(e) = t.persist(ws) {
        return e;
    }
    ToolOutput::ok(
        json!({"negatives": n}),
        &warnings,
        format!("{n} campaign negatives"),
    )
}

fn build_assets(a: SetAssetsArgs) -> Assets {
    let opt = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    Assets {
        sitelinks: a
            .sitelinks
            .into_iter()
            .map(|s| Sitelink {
                text: s.text,
                description1: opt(s.description1),
                description2: opt(s.description2),
                url: s.url,
            })
            .collect(),
        callouts: a.callouts,
        snippets: a
            .snippets
            .into_iter()
            .map(|s| Snippet {
                header: s.header,
                values: s.values,
            })
            .collect(),
    }
}

async fn set_assets(t: &MissionTools, slug: &str, a: SetAssetsArgs) -> ToolOutput {
    let mut guard = t.ws.lock().await;
    let ws: &mut Workspace = &mut guard;
    let Some(ci) = campaign_index(ws, slug) else {
        return not_found(slug);
    };
    if let Some(refused) = group_only_refusal(ws, ci, "assets", "set_assets") {
        return refused;
    }
    let mut candidate = ws.account.campaigns[ci].clone();
    candidate.assets = Some(build_assets(a));
    let rules = Rules::new(&ws.input, t.settings.max_ad_groups);
    let found = rules.campaign(&candidate, ws.account.brand_kit.as_ref(), false, "campaign");
    let (errors, warnings) = split(
        found
            .into_iter()
            .filter(|i| i.path.starts_with("campaign.assets"))
            .collect(),
    );
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("set_assets: {} errors", errors.len()),
        );
    }
    let summary = candidate.assets.as_ref().map_or(String::new(), |a| {
        format!(
            "assets: {} sitelinks, {} callouts, {} snippets",
            a.sitelinks.len(),
            a.callouts.len(),
            a.snippets.len()
        )
    });
    ws.account.campaigns[ci] = candidate;
    if let Err(e) = t.persist(ws) {
        return e;
    }
    ToolOutput::ok(json!({"saved": true}), &warnings, summary)
}

fn campaign_issues(ws: &Workspace, c: &Campaign, max_ad_groups: usize) -> Vec<Issue> {
    let rules = Rules::new(&ws.input, max_ad_groups);
    let mut issues = rules.campaign(c, ws.account.brand_kit.as_ref(), true, "campaign");
    // `set_assets` is E47 on a campaign kept only for some groups, so it cannot be asked for.
    let group_only = ws
        .live
        .as_ref()
        .is_some_and(|l| l.performance.scope.group_only(&c.name));
    if c.assets.is_none() && !group_only {
        issues.push(Issue::error("E12", "campaign.assets", "assets are not set"));
    }
    issues
}

async fn validate(t: &MissionTools, slug: &str) -> ToolOutput {
    let ws = t.ws.lock().await;
    let Some(ci) = campaign_index(&ws, slug) else {
        return not_found(slug);
    };
    let (errors, warnings) = split(campaign_issues(
        &ws,
        &ws.account.campaigns[ci],
        t.settings.max_ad_groups,
    ));
    let summary = format!(
        "validate: {} errors, {} warnings",
        errors.len(),
        warnings.len()
    );
    ToolOutput::ok(
        json!({"errors": errors, "warnings": warnings}),
        &[],
        summary,
    )
}

async fn finish(t: &MissionTools, slug: &str) -> ToolOutput {
    let ws = t.ws.lock().await;
    let Some(ci) = campaign_index(&ws, slug) else {
        return not_found(slug);
    };
    let (errors, warnings) = split(campaign_issues(
        &ws,
        &ws.account.campaigns[ci],
        t.settings.max_ad_groups,
    ));
    if !errors.is_empty() {
        return ToolOutput::fail_issues(
            &errors,
            &warnings,
            format!("finish: {} errors", errors.len()),
        );
    }
    t.mark_finished();
    ToolOutput::ok(
        json!({"ad_groups": ws.account.campaigns[ci].ad_groups.len()}),
        &warnings,
        "campaign finished",
    )
}
