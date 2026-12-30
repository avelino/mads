//! `mads generate --alongside`: new campaigns next to a live account, built from the products the
//! advertiser approved in `gaps.toml` (issue #122). The run starts from an empty base: every
//! campaign of the reports is outside it, so no file gets a row for them, and the account cap
//! counts what they spend. The campaigns and ad groups are fixed here, before any mission runs.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    gaps::{
        LiveNegative, SEEDS_PER_PRODUCT, SuggestedCampaign, SuggestedProduct, demand_by_product,
        name_words, serving_keywords, text_words,
    },
    google::{
        Account, BidStrategy, Campaign, CampaignKind, Intent, Keyword, MIN_CAMPAIGN_BUDGET,
        MatchType, PlannedAdGroup, Rules, fold_accents, normalize,
    },
    input::{CatalogItem, ExportStatus, Input, page_key, slugify},
    money::Cents,
    perf::{
        AccountDetail, Demand, Live, LiveKeyword, Performance, ProductDemand, ReportInput,
        ReportKind, ReportedMatch, account_detail, digest,
    },
    workspace::Workspace,
};

/// Exact keywords a product gets at most: its seeds with the most clicks in the search terms
/// report. The exact keyword wins the auction for that very search over a phrase one.
pub const EXACT_TWINS: usize = 5;

/// What `generate --alongside` and its optimize runs print when no keywords report came: E52 has
/// no live keyword to check against.
pub const NO_KEYWORDS_WARNING: &str =
    "warning: no keywords report: E52 could not check the keywords of the live campaigns";

/// `NO_KEYWORDS_WARNING` for an `--alongside` run whose reports have no keywords report.
pub fn unchecked_warning(p: &Performance) -> Option<&'static str> {
    (p.alongside && p.missing_reports.contains(&ReportKind::Keywords))
        .then_some(NO_KEYWORDS_WARNING)
}

/// Campaigns one account plan holds at most (`Rules::account`).
const MAX_CAMPAIGNS: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum AlongsideError {
    #[error(
        "business.toml has [focus]: --alongside builds the products approved in gaps.toml, so remove [focus] or use another business.toml"
    )]
    Focus,
    #[error(
        "--alongside needs the campaigns report, exported with paused and removed campaigns too: a new campaign named like an old one would change it on import"
    )]
    NoCampaignsReport,
    #[error("gaps.toml approves no product: set approved = true on the products to build")]
    NoneApproved,
    #[error("gaps.toml campaign '{campaign}' approves '{id}', which is not in the catalog")]
    UnknownProduct { campaign: String, id: String },
    #[error("gaps.toml approves '{0}' more than once: keep it in one campaign")]
    DuplicateProduct(String),
    #[error(
        "gaps.toml has url {gaps} for '{id}' and the catalog has {catalog}: the catalog wins, so rerun mads gaps to write the catalog page in gaps.toml"
    )]
    UrlMismatch {
        id: String,
        gaps: String,
        catalog: String,
    },
    #[error(
        "gaps.toml keyword '{seed}' of '{id}' cannot be a keyword: {problem}. Edit or remove it in gaps.toml"
    )]
    BadSeed {
        id: String,
        seed: String,
        problem: String,
    },
    #[error(
        "E52: phrase seed '{keyword}' of '{id}' in gaps.toml is already a phrase keyword of the live campaign '{campaign}': remove it from gaps.toml, since this run adds no keyword the live account serves with the same match type"
    )]
    LiveKeyword {
        id: String,
        keyword: String,
        campaign: String,
    },
    #[error(
        "gaps.toml gives '{id}' {count} keywords and a product keeps at most {SEEDS_PER_PRODUCT}: remove some in gaps.toml"
    )]
    TooManySeeds { id: String, count: usize },
    #[error(
        "gaps.toml campaigns '{first}' and '{second}' make the same campaign slug '{slug}': rename one, each block becomes its own campaign"
    )]
    SameSlug {
        first: String,
        second: String,
        slug: String,
    },
    #[error("gaps.toml campaign name '{0}' needs letters or digits: it becomes the campaign name")]
    NoSlug(String),
    #[error(
        "E51: '{0}' is the name of a campaign the live account has: rename it in gaps.toml (the import matches campaigns by name)"
    )]
    NameTaken(String),
    #[error(
        "gaps.toml approves products in {0} campaigns and an account plan holds at most {MAX_CAMPAIGNS}: approve fewer categories"
    )]
    TooManyCampaigns(usize),
    #[error(
        "gaps.toml approves {} and the run is limited to {}: approve fewer or raise --max-ad-groups",
        counted(*count, "product", "products"),
        counted(*max, "ad group", "ad groups")
    )]
    TooManyGroups { count: usize, max: usize },
    #[error(
        "--daily-budget {budget} cannot give {} the 1.00 a campaign needs at least",
        each_campaign(*campaigns)
    )]
    BudgetTooSmall { budget: String, campaigns: usize },
    #[error("the campaigns built from gaps.toml break the account rules: {0}")]
    Plan(String),
    #[error(
        "the live campaigns spend {outside} a day and guardrails.max_account_daily is {cap}: lower --daily-budget to {room} or less (this run never changes a live campaign)"
    )]
    OverCap {
        outside: String,
        cap: String,
        room: String,
    },
    #[error(
        "the live campaigns spend {outside} a day and guardrails.max_account_daily is {cap}, which leaves no room for new campaigns: raise guardrails.max_account_daily in business.toml"
    )]
    NoRoom { outside: String, cap: String },
    #[error(
        "guardrails.max_account_daily is set and these live campaigns, enabled or with no status in the report, have no daily budget in it: {0}: export the campaigns report with the Budget column, so the cap can count what they spend"
    )]
    NoLiveBudget(String),
}

/// What `--alongside` takes from the command line.
#[derive(Debug, Clone)]
pub struct AlongsideOptions {
    /// The daily budget of the new campaigns, not of the whole account.
    pub daily_budget: Cents,
    /// Paused unless the advertiser asks for enabled.
    pub status: ExportStatus,
    pub max_ad_groups: usize,
}

/// One campaign to build: its name in `gaps.toml`, its approved products, catalog first, and the
/// negatives `gaps.toml` suggests for the live campaigns.
struct Approved<'a> {
    name: String,
    products: Vec<(&'a CatalogItem, &'a SuggestedProduct)>,
    live_negative: &'a [LiveNegative],
}

/// The workspace of a first `--alongside` run, or why it cannot start. Nothing is written.
pub fn alongside_workspace(
    mut input: Input,
    files: &[ReportInput],
    gaps: &[SuggestedCampaign],
    opts: &AlongsideOptions,
) -> Result<Workspace, AlongsideError> {
    if input.focus.is_some() {
        return Err(AlongsideError::Focus);
    }
    // Search only: the run adds text campaigns for products people already search for.
    input.apps.clear();
    input.formats.clear();
    input.budget.daily = opts.daily_budget;
    input.export.status = opts.status;
    let mut performance = digest(files, &Account::default());
    if performance.campaigns_unread() {
        return Err(AlongsideError::NoCampaignsReport);
    }
    performance.alongside = true;
    performance.plan_fixed = true;
    let approved = approved(gaps, &input.catalog)?;
    check_limits(&approved, &performance, opts)?;
    check_cap(&input, &performance)?;
    know_the_account(&mut performance, &account_detail(files), &approved, &input)?;
    let campaigns = build(&approved, &input, &performance, opts.daily_budget)?;
    performance.own_campaigns = campaigns.iter().map(|c| c.name.clone()).collect();
    let mut ws = Workspace::new(input);
    ws.account.campaigns = campaigns;
    ws.live = Some(Live {
        baseline: Account::default(),
        performance,
    });
    Ok(ws)
}

/// The approved products of each campaign, checked against the catalog. A campaign with no
/// approved product is left out.
fn approved<'a>(
    gaps: &'a [SuggestedCampaign],
    catalog: &'a [CatalogItem],
) -> Result<Vec<Approved<'a>>, AlongsideError> {
    check_slugs(gaps)?;
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    for c in gaps {
        let mut products = Vec::new();
        for p in c.product.iter().filter(|p| p.approved) {
            let item = catalog_item(c, p, catalog)?;
            if !ids.insert(p.id.clone()) {
                return Err(AlongsideError::DuplicateProduct(p.id.clone()));
            }
            products.push((item, p));
        }
        if !products.is_empty() {
            out.push(Approved {
                name: c.name.clone(),
                products,
                live_negative: &c.live_negative,
            });
        }
    }
    if out.is_empty() {
        return Err(AlongsideError::NoneApproved);
    }
    Ok(out)
}

/// Every block name makes a campaign slug, the id of its mission, and no two make the same one.
fn check_slugs(gaps: &[SuggestedCampaign]) -> Result<(), AlongsideError> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for c in gaps {
        let slug = slugify(&c.name);
        if slug.is_empty() {
            return Err(AlongsideError::NoSlug(c.name.clone()));
        }
        if let Some(first) = seen.insert(slug.clone(), &c.name) {
            return Err(AlongsideError::SameSlug {
                first: first.to_string(),
                second: c.name.clone(),
                slug,
            });
        }
    }
    Ok(())
}

/// The catalog item of an approved product, on the same page as in `gaps.toml`.
fn catalog_item<'a>(
    c: &SuggestedCampaign,
    p: &SuggestedProduct,
    catalog: &'a [CatalogItem],
) -> Result<&'a CatalogItem, AlongsideError> {
    let item =
        catalog
            .iter()
            .find(|i| i.id == p.id)
            .ok_or_else(|| AlongsideError::UnknownProduct {
                campaign: c.name.clone(),
                id: p.id.clone(),
            })?;
    if page_key(&p.url).is_none() || page_key(&p.url) != page_key(&item.url) {
        return Err(AlongsideError::UrlMismatch {
            id: p.id.clone(),
            gaps: p.url.clone(),
            catalog: item.url.clone(),
        });
    }
    Ok(item)
}

/// What the run keeps about the live account: the serving keywords of its products (E52), the
/// seeds and their exact twins checked against them, the baseline of their searches and the
/// negatives `gaps.toml` suggests for the live campaigns.
fn know_the_account(
    performance: &mut Performance,
    detail: &AccountDetail,
    approved: &[Approved],
    input: &Input,
) -> Result<(), AlongsideError> {
    let ids: Vec<String> = approved
        .iter()
        .flat_map(|a| &a.products)
        .map(|(_, p)| p.id.clone())
        .collect();
    let none = BTreeSet::new();
    let written = approved
        .iter()
        .flat_map(|a| &a.products)
        .flat_map(|(_, p)| &p.keywords);
    performance.seed_words = seed_words(written);
    let words = product_words(&input.catalog, &ids, &performance.seed_words);
    performance.live_keywords = live_keywords(detail, &words, &none);
    let live = Live {
        baseline: Account::default(),
        performance: performance.clone(),
    };
    let check = Check {
        rules: Rules::new(input, usize::MAX),
        input,
        live: &live,
    };
    performance.seeds = seeds(approved, &check)?;
    performance.exact_seeds = exact_twins(approved, &performance.seeds, detail, &check)?;
    performance.demand_before = demand(detail, &input.catalog, &ids, &none);
    performance.live_negatives = live_negatives(approved);
    Ok(())
}

/// What a keyword of `gaps.toml` is checked with before the run exists.
struct Check<'a> {
    rules: Rules<'a>,
    input: &'a Input,
    live: &'a Live,
}

/// The seeds of every approved product by catalog id, `normalize`d, once each with accents
/// folded (`carmenere` and `carménère` are one search), the first spelling kept. A seed the
/// keyword rules refuse, or that serves as phrase in a live campaign, is refused here: no agent
/// could fix it.
fn seeds(
    approved: &[Approved],
    check: &Check,
) -> Result<BTreeMap<String, Vec<String>>, AlongsideError> {
    let mut out = BTreeMap::new();
    for a in approved {
        for (_, p) in &a.products {
            let mut seen = BTreeSet::new();
            let kept: Vec<String> = p
                .keywords
                .iter()
                .map(|k| normalize(k))
                .filter(|k| !k.is_empty() && seen.insert(fold_accents(k)))
                .collect();
            if kept.len() > SEEDS_PER_PRODUCT {
                return Err(AlongsideError::TooManySeeds {
                    id: p.id.clone(),
                    count: kept.len(),
                });
            }
            for seed in &kept {
                check_seed(check, &a.name, &p.id, seed)?;
            }
            if !kept.is_empty() {
                out.insert(p.id.clone(), kept);
            }
        }
    }
    Ok(out)
}

/// By catalog id, the seeds with clicks in the search terms report, most clicks first,
/// `EXACT_TWINS` at most, each checked as an exact keyword. A seed the live account serves as
/// exact (E52) gives its place to the next one.
fn exact_twins(
    approved: &[Approved],
    seeds: &BTreeMap<String, Vec<String>>,
    detail: &AccountDetail,
    check: &Check,
) -> Result<BTreeMap<String, Vec<String>>, AlongsideError> {
    let clicks = term_clicks(detail);
    let mut out = BTreeMap::new();
    for a in approved {
        for (_, p) in &a.products {
            let ranked = by_clicks(seeds.get(&p.id).map_or(&[][..], Vec::as_slice), &clicks);
            let mut twins = Vec::new();
            for seed in ranked {
                if twins.len() == EXACT_TWINS {
                    break;
                }
                let k = check_rules(check, &p.id, &seed, MatchType::Exact)?;
                // A twin the live account serves as exact is skipped: the phrase seed still runs.
                if check.live.live_keyword(&a.name, &k).is_none() {
                    twins.push(seed);
                }
            }
            if !twins.is_empty() {
                out.insert(p.id.clone(), twins);
            }
        }
    }
    Ok(out)
}

/// Clicks of every search term of the reports by text with accents folded (`fold_accents`: one
/// search for Google), summed over campaigns.
fn term_clicks(detail: &AccountDetail) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let groups = detail.campaigns().iter().flat_map(|c| &c.ad_groups);
    for t in groups.flat_map(|g| &g.search_terms) {
        *out.entry(fold_accents(&t.text)).or_insert(0) += t.metrics.clicks;
    }
    out
}

/// The seeds with clicks, most first, `gaps.toml` order on a tie.
fn by_clicks(seeds: &[String], clicks: &BTreeMap<String, u64>) -> Vec<String> {
    let mut with: Vec<(&String, u64)> = seeds
        .iter()
        .filter_map(|s| {
            let c = clicks.get(&fold_accents(s)).filter(|c| **c > 0)?;
            Some((s, *c))
        })
        .collect();
    with.sort_by_key(|w| std::cmp::Reverse(w.1));
    with.into_iter().map(|(s, _)| s.clone()).collect()
}

/// A keyword of `gaps.toml` as the run would write it, checked with the rules of any keyword.
fn check_rules(
    check: &Check,
    id: &str,
    text: &str,
    match_type: MatchType,
) -> Result<Keyword, AlongsideError> {
    let k = Keyword {
        text: text.to_string(),
        match_type,
    };
    let mut issues = Vec::new();
    let negatives = &check.input.campaign_negatives;
    check
        .rules
        .keyword(&mut issues, "keyword", &k, negatives, &[]);
    match issues.into_iter().find(|i| i.is_error()) {
        Some(i) => Err(AlongsideError::BadSeed {
            id: id.to_string(),
            seed: text.to_string(),
            problem: format!("{} {}", i.code, i.message),
        }),
        None => Ok(k),
    }
}

/// A phrase seed: the rules, then E52, since mads adds it to every upsert and no agent could drop
/// it.
fn check_seed(check: &Check, campaign: &str, id: &str, seed: &str) -> Result<(), AlongsideError> {
    let k = check_rules(check, id, seed, MatchType::Phrase)?;
    match check.live.live_keyword(campaign, &k) {
        Some(l) => Err(AlongsideError::LiveKeyword {
            id: id.to_string(),
            keyword: seed.to_string(),
            campaign: l.campaign.clone(),
        }),
        None => Ok(()),
    }
}

/// The words of the name and aliases of the products `ids`, folded, connectors left out, and
/// `seed_words`: a live keyword with one of them may bid on the searches of the run.
pub fn product_words(
    catalog: &[CatalogItem],
    ids: &[String],
    seed_words: &BTreeSet<String>,
) -> BTreeSet<String> {
    let names = catalog
        .iter()
        .filter(|item| ids.contains(&item.id))
        .flat_map(name_words);
    names.chain(seed_words.iter().cloned()).collect()
}

/// The words of `gaps.toml` keywords as `product_words` reads them (`Performance.seed_words`).
pub fn seed_words<'a>(seeds: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    seeds.into_iter().flat_map(|s| text_words(s)).collect()
}

/// The phrase and exact keywords that serve in a campaign not in `own` (by `normalize`) and share
/// one of `words` (`product_words`), once each by campaign, match type and text with accents
/// folded (E52 compares them so), the first spelling kept, in report order. A keyword need not
/// name a whole product: a live "malbec" bids on the same searches as a new "malbec". Broad is
/// left out: a plan cannot write it.
pub fn live_keywords(
    detail: &AccountDetail,
    words: &BTreeSet<String>,
    own: &BTreeSet<String>,
) -> Vec<LiveKeyword> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<LiveKeyword> = Vec::new();
    for (campaign, k) in serving_keywords(detail) {
        let ours = text_words(&k.text).iter().any(|w| words.contains(w));
        if !ours || own.contains(&normalize(campaign)) {
            continue;
        }
        let match_type = match k.match_type {
            Some(ReportedMatch::Exact) => MatchType::Exact,
            Some(ReportedMatch::Phrase) => MatchType::Phrase,
            _ => continue,
        };
        let exact = match_type == MatchType::Exact;
        let key = (campaign.to_string(), exact, fold_accents(&k.text));
        if seen.insert(key) {
            out.push(LiveKeyword {
                campaign: campaign.to_string(),
                text: normalize(&k.text),
                match_type,
            });
        }
    }
    out
}

/// The searches of the products `ids` in every campaign, and in the campaigns `own` names. None
/// without a search terms report: there is nothing to measure.
pub fn demand(
    detail: &AccountDetail,
    catalog: &[CatalogItem],
    ids: &[String],
    own: &BTreeSet<String>,
) -> Option<Demand> {
    if detail.missing.contains(&ReportKind::SearchTerms) {
        return None;
    }
    let all = demand_by_product(detail, catalog);
    let run = demand_by_product(&detail.only(own), catalog);
    let products = ids
        .iter()
        .filter_map(|id| {
            let i = catalog.iter().position(|item| item.id == *id)?;
            Some(ProductDemand {
                id: id.clone(),
                name: catalog[i].name.clone(),
                all: all.get(i).cloned().unwrap_or_default(),
                run: run.get(i).cloned().unwrap_or_default(),
            })
        })
        .collect();
    Some(Demand {
        window: detail.window.clone(),
        mixed_windows: detail.mixed_windows,
        products,
    })
}

/// The `live_negative` of the approved blocks, each keyword kept only when it is a seed of an
/// approved product of its block, merged by campaign.
fn live_negatives(approved: &[Approved]) -> Vec<LiveNegative> {
    let mut out: Vec<LiveNegative> = Vec::new();
    for a in approved {
        let seeds: BTreeSet<String> = a
            .products
            .iter()
            .flat_map(|(_, p)| &p.keywords)
            .map(|k| normalize(k))
            .collect();
        for n in a.live_negative {
            let kept = n.keywords.iter().filter(|k| seeds.contains(&normalize(k)));
            add_negatives(&mut out, &n.campaign, kept);
        }
    }
    out.retain(|n| !n.keywords.is_empty());
    out
}

fn add_negatives<'a>(
    out: &mut Vec<LiveNegative>,
    campaign: &str,
    keywords: impl Iterator<Item = &'a String>,
) {
    let key = normalize(campaign);
    let at = match out.iter().position(|n| normalize(&n.campaign) == key) {
        Some(i) => i,
        None => {
            out.push(LiveNegative {
                campaign: campaign.to_string(),
                keywords: Vec::new(),
            });
            out.len() - 1
        }
    };
    for k in keywords {
        let has = out[at]
            .keywords
            .iter()
            .any(|o| normalize(o) == normalize(k));
        if !has {
            out[at].keywords.push(k.clone());
        }
    }
}

/// `mads optimize` of an `--alongside` run: the live keywords again from the new reports, the
/// baseline kept, and the same searches in the new period. The run's own campaigns are
/// `Performance.own_campaigns` plus the names of `account`, the base run's account. The words of
/// the seeds are inherited (`Performance.seed_words`), the seeds are not: the words of `old`'s
/// seeds are added for a first run saved before `seed_words` existed.
pub fn refresh(
    old: &Performance,
    account: &Account,
    catalog: &[CatalogItem],
    files: &[ReportInput],
    performance: &mut Performance,
) {
    if !performance.alongside {
        return;
    }
    performance.own_campaigns = own_campaigns(old, account);
    let own: BTreeSet<String> = performance
        .own_campaigns
        .iter()
        .map(|n| normalize(n))
        .collect();
    let ids = run_products(old, account);
    let detail = account_detail(files);
    performance.seed_words = old.seed_words.clone();
    performance
        .seed_words
        .extend(seed_words(old.seeds.values().flatten()));
    let words = product_words(catalog, &ids, &performance.seed_words);
    performance.live_keywords = live_keywords(&detail, &words, &own);
    performance.demand_before = old.demand_before.clone();
    if let Some(before) = &old.demand_before {
        let ids: Vec<String> = before.products.iter().map(|p| p.id.clone()).collect();
        performance.demand_now = demand(&detail, catalog, &ids, &own);
    }
}

/// The run's campaigns: the inherited list, then the names of `account`, once each by
/// `normalize`, the first spelling kept. A campaign an optimize added is in the account only, and
/// one a scoped run left out is in the list only.
fn own_campaigns(old: &Performance, account: &Account) -> Vec<String> {
    let names = old
        .own_campaigns
        .iter()
        .chain(account.campaigns.iter().map(|c| &c.name));
    let mut seen = BTreeSet::new();
    names
        .filter(|n| seen.insert(normalize(n)))
        .cloned()
        .collect()
}

/// The catalog ids of the run: its ad groups', then the baseline's, which keeps the products of
/// a campaign a scoped run left out of its account. Once each.
fn run_products(old: &Performance, account: &Account) -> Vec<String> {
    let before = old
        .demand_before
        .iter()
        .flat_map(|d| &d.products)
        .map(|p| &p.id);
    let groups = account.campaigns.iter().flat_map(|c| &c.planned_ad_groups);
    let mut ids: Vec<String> = Vec::new();
    for id in groups.flat_map(|g| &g.entity_ids).chain(before) {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// E51 before any mission, and the counts one account plan allows.
fn check_limits(
    approved: &[Approved],
    performance: &Performance,
    opts: &AlongsideOptions,
) -> Result<(), AlongsideError> {
    let live = Live {
        baseline: Account::default(),
        performance: performance.clone(),
    };
    let known = live.known_campaigns();
    if let Some(a) = approved
        .iter()
        .find(|a| known.contains(&crate::google::normalize(&a.name)))
    {
        return Err(AlongsideError::NameTaken(a.name.clone()));
    }
    if approved.len() > MAX_CAMPAIGNS {
        return Err(AlongsideError::TooManyCampaigns(approved.len()));
    }
    let count: usize = approved.iter().map(|a| a.products.len()).sum();
    if count > opts.max_ad_groups {
        return Err(AlongsideError::TooManyGroups {
            count,
            max: opts.max_ad_groups,
        });
    }
    Ok(())
}

/// One Search campaign per approved block, one ad group per product on its catalog page. The
/// budget gives each campaign the 1.00 it needs at least, then splits the rest by products.
fn build(
    approved: &[Approved],
    input: &Input,
    performance: &Performance,
    daily: Cents,
) -> Result<Vec<Campaign>, AlongsideError> {
    let shares = split_budget(approved, daily)?;
    let campaigns: Vec<Campaign> = approved
        .iter()
        .zip(shares)
        .map(|(a, budget)| campaign(a, input, budget, performance))
        .collect();
    let candidate = Account {
        brand_kit: None,
        campaigns,
    };
    let errors: Vec<String> = Rules::new(input, usize::MAX)
        .account(&candidate, false)
        .into_iter()
        .filter(|i| i.is_error())
        .map(|i| format!("{} {}: {}", i.code, i.path, i.message))
        .collect();
    if !errors.is_empty() {
        return Err(AlongsideError::Plan(errors.join("; ")));
    }
    Ok(candidate.campaigns)
}

/// `guardrails.max_account_daily` holds the new campaigns plus what the enabled live ones spend.
/// Only `--daily-budget` can make room: this mode never changes a live campaign.
fn check_cap(input: &Input, performance: &Performance) -> Result<(), AlongsideError> {
    let Some(cap) = input.guardrails.max_account_daily else {
        return Ok(());
    };
    let unknown = performance.outside_without_budget();
    if !unknown.is_empty() {
        return Err(AlongsideError::NoLiveBudget(unknown.join(", ")));
    }
    let outside = performance.outside_enabled_daily();
    let money = |c: Cents| c.format_budget(false);
    if outside >= cap {
        return Err(AlongsideError::NoRoom {
            outside: money(outside),
            cap: money(cap),
        });
    }
    if input.budget.daily.0.saturating_add(outside.0) <= cap.0 {
        return Ok(());
    }
    Err(AlongsideError::OverCap {
        outside: money(outside),
        cap: money(cap),
        room: money(Cents(cap.0 - outside.0)),
    })
}

/// `n` and the noun, in the singular when `n` is 1.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The campaigns a budget is split over, as the object of "cannot give".
fn each_campaign(n: usize) -> String {
    if n == 1 {
        "the 1 campaign".to_string()
    } else {
        format!("each of the {n} campaigns")
    }
}

/// The least a campaign takes (`E06`) to each one first, then the rest by products, the remainder
/// to the first: the shares sum to `daily` exactly.
fn split_budget(approved: &[Approved], daily: Cents) -> Result<Vec<Cents>, AlongsideError> {
    let min = MIN_CAMPAIGN_BUDGET.0;
    let Some(rest) = daily.0.checked_sub(min * approved.len() as u64) else {
        return Err(AlongsideError::BudgetTooSmall {
            budget: daily.format_budget(false),
            campaigns: approved.len(),
        });
    };
    let total = approved
        .iter()
        .map(|a| a.products.len() as u128)
        .sum::<u128>();
    // In u128: the rest times a count of products passes u64 for a huge budget.
    let share = |n: usize| u128::from(rest) * n as u128 / total.max(1);
    let mut shares: Vec<u64> = approved
        .iter()
        .map(|a| min + u64::try_from(share(a.products.len())).unwrap_or(rest))
        .collect();
    let given: u64 = shares.iter().sum();
    if let Some(first) = shares.first_mut() {
        *first += daily.0 - given;
    }
    Ok(shares.into_iter().map(Cents).collect())
}

fn campaign(
    a: &Approved,
    input: &Input,
    daily_budget: Cents,
    performance: &Performance,
) -> Campaign {
    Campaign {
        name: a.name.clone(),
        slug: slugify(&a.name),
        kind: CampaignKind::Search,
        app_store: None,
        intent: Intent::Catalog,
        daily_budget,
        // A new campaign has no conversions to bid on yet: clicks first, no cap.
        bid_strategy: BidStrategy::MaximizeClicks { max_cpc: None },
        rationale: format!(
            "From gaps.toml: {} that people search for and no live keyword reaches.",
            counted(a.products.len(), "approved product", "approved products")
        ),
        planned_ad_groups: a
            .products
            .iter()
            .map(|(i, p)| group(i, performance, &p.id))
            .collect(),
        ad_groups: Vec::new(),
        asset_groups: Vec::new(),
        negatives: input.campaign_negatives.clone(),
        assets: None,
    }
}

/// The group of one product. The theme lists the real searches `mads gaps` found for it: every
/// upsert of the group keeps them as phrase keywords (`Performance.seeds`), and the ones with
/// the most clicks as exact keywords too (`Performance.exact_seeds`).
fn group(item: &CatalogItem, performance: &Performance, id: &str) -> PlannedAdGroup {
    let mut theme = match performance.seeds.get(id).filter(|s| !s.is_empty()) {
        None => format!("{}: people search for it by name", item.name),
        Some(seeds) => format!(
            "{}: real searches no live keyword reaches, which mads keeps as phrase keywords of this group: {}",
            item.name,
            seeds.join(", ")
        ),
    };
    if let Some(twins) = performance.exact_seeds.get(id).filter(|t| !t.is_empty()) {
        theme.push_str(&format!(
            "; the ones with the most clicks are also exact keywords: {}",
            twins.join(", ")
        ));
    }
    PlannedAdGroup {
        name: item.name.clone(),
        theme,
        entity_ids: vec![item.id.clone()],
        final_url: item.url.clone(),
    }
}

#[cfg(test)]
mod tests;
