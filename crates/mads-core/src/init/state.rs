use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{ColorNote, DESIGN_FILE, DesignDraft, RESEARCH_FILE, ResearchDraft, render_design};
use crate::{
    google::Issue,
    input::{
        AllowedUrls, InputError, ResolvedStrategy, STRATEGY_FILE, StrategyIntent, bare_host,
        page_key, parse_catalog, parse_input_toml, strategy::product_key,
    },
    money::Cents,
};

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageDraft {
    pub name: String,
    pub url: String,
}

/// The `[business]` table an agent proposes from the website.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusinessDraft {
    pub name: String,
    /// The site's main URL.
    pub url: String,
    /// BCP 47 tag of the site's main language, such as pt-BR.
    pub language: String,
    /// 1 to 10 Google location names where the buyers are: a country such as Brazil, or canonical
    /// names such as `Belo Horizonte,State of Minas Gerais,Brazil`.
    pub locations: Vec<String>,
    /// What the ads should achieve, in a few words.
    pub goal: String,
    /// What the business is, who it is for and what makes it different. 20 to 4000 characters.
    pub description: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub conversion_tracking: bool,
    /// Defaults to the business name when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brand_terms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competitors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    /// Up to 20 key pages that can become sitelinks. URLs must come from fetched pages or the sitemap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PageDraft>,
    /// The one offer the account advertises. Leave empty to advertise the whole business.
    #[serde(default, skip_serializing)]
    pub focus: FocusDraft,
    /// Google Ads restricted content categories the business falls in, an empty list for none.
    /// Required, so the choice is always made and written down.
    pub restricted: Vec<crate::input::RestrictedCategory>,
    /// Only with a campaign strategy in the task: the products it advertises.
    #[serde(default, skip_serializing)]
    pub strategy: StrategyDraft,
}

/// `[strategy]` of business.toml: what the agent writes of it, the rest comes from the task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrategyDraft {
    /// With a strategy that has no products: the pages of the items you picked, at most `top`. Fetched or in the sitemap.
    #[serde(default)]
    pub products: Vec<String>,
}

/// `[focus]` of business.toml: a name and the pages of one offer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FocusDraft {
    /// The offer as people say it, such as a route, a product line or a location.
    #[serde(default)]
    pub name: String,
    /// The page of the offer and its close variants (such as the other direction of a route). Fetched or in the sitemap.
    #[serde(default)]
    pub urls: Vec<String>,
    /// Groups of words every search about the offer has, one group per part of it, each with the ways
    /// people write that part. For a route: the origin's names, then the destination's names.
    #[serde(default)]
    pub terms: Vec<Vec<String>>,
}

impl FocusDraft {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.urls.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogDraft {
    pub name: String,
    /// Page of this item. Must come from fetched pages or the sitemap.
    pub url: String,
    #[serde(default)]
    pub category: String,
    /// Other ways people write the name.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// True when the name is someone else's trademark.
    #[serde(default)]
    pub third_party: bool,
    #[serde(default)]
    pub notes: String,
    /// The `image` that fetch_page showed for this item's page: a real photo of the item. Empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    pub skipped: usize,
}

#[derive(Serialize)]
struct OutBudget<'a> {
    daily: f64,
    currency: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_cpc: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_cpa: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_cpi: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_cpa_in_app: Option<&'a toml::Value>,
}

/// What a person wrote in an earlier business.toml that init does not draft. `--force` keeps it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeptByHand {
    max_cpc: Option<toml::Value>,
    target_cpa: Option<toml::Value>,
    target_cpi: Option<toml::Value>,
    target_cpa_in_app: Option<toml::Value>,
    export: Option<toml::Value>,
    campaigns: Option<toml::Value>,
    apps: Vec<crate::input::App>,
    google_ads: Option<toml::Value>,
    guardrails: Option<toml::Value>,
}

impl KeptByHand {
    /// Reads `[export]`, `[campaigns]`, `[google_ads]`, `[guardrails]` and `budget.max_cpc`, `target_cpa`, `target_cpi`, `target_cpa_in_app` from an earlier file. Unparsable text keeps nothing.
    pub fn from_toml(text: &str) -> Self {
        let Ok(old) = text.parse::<toml::Table>() else {
            return Self::default();
        };
        Self {
            max_cpc: old.get("budget").and_then(|b| b.get("max_cpc")).cloned(),
            target_cpa: old.get("budget").and_then(|b| b.get("target_cpa")).cloned(),
            target_cpi: old.get("budget").and_then(|b| b.get("target_cpi")).cloned(),
            target_cpa_in_app: old
                .get("budget")
                .and_then(|b| b.get("target_cpa_in_app"))
                .cloned(),
            export: old.get("export").cloned(),
            campaigns: old.get("campaigns").cloned(),
            apps: old.get("app").map(kept_apps).unwrap_or_default(),
            google_ads: old.get("google_ads").cloned(),
            guardrails: old.get("guardrails").cloned(),
        }
    }

    /// The names of what is kept, for the progress output.
    pub fn names(&self) -> Vec<&'static str> {
        [
            ("budget.max_cpc", self.max_cpc.is_some()),
            ("budget.target_cpa", self.target_cpa.is_some()),
            ("budget.target_cpi", self.target_cpi.is_some()),
            ("budget.target_cpa_in_app", self.target_cpa_in_app.is_some()),
            ("[export]", self.export.is_some()),
            ("[campaigns]", self.campaigns.is_some()),
            ("[app]", !self.apps.is_empty()),
            ("[google_ads]", self.google_ads.is_some()),
            ("[guardrails]", self.guardrails.is_some()),
        ]
        .into_iter()
        .filter_map(|(n, kept)| kept.then_some(n))
        .collect()
    }
}

#[derive(Serialize)]
struct OutFileRef {
    file: &'static str,
}

#[derive(Serialize)]
struct OutStrategy<'a> {
    name: &'a str,
    intent: &'static str,
    products: Vec<String>,
    min_share: u8,
    file: &'static str,
}

#[derive(Serialize)]
struct OutBrand<'a> {
    logo: &'a str,
}

/// One app is written as `[app]`, more as `[[app]]`.
#[derive(Serialize)]
#[serde(untagged)]
enum OutApps<'a> {
    One(&'a crate::input::App),
    Many(&'a [crate::input::App]),
}

/// `[app]` and `[[app]]` of an earlier file. What does not parse is dropped.
fn kept_apps(value: &toml::Value) -> Vec<crate::input::App> {
    match value {
        toml::Value::Array(_) => value.clone().try_into().unwrap_or_default(),
        _ => value.clone().try_into().ok().into_iter().collect(),
    }
}

#[derive(Serialize)]
struct OutFile<'a> {
    business: &'a BusinessDraft,
    budget: OutBudget<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog: Option<OutFileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    research: Option<OutFileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    brand: Option<OutBrand<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design: Option<OutFileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    focus: Option<&'a FocusDraft>,
    #[serde(skip_serializing_if = "Option::is_none")]
    strategy: Option<OutStrategy<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<OutApps<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    export: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    campaigns: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    google_ads: Option<&'a toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guardrails: Option<&'a toml::Value>,
}

/// The files `init` writes. `csv` and `research` are absent when there is nothing to put in them.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedFiles {
    pub toml: String,
    pub csv: Option<String>,
    pub research: Option<String>,
    pub design: Option<String>,
    /// `STRATEGY.md`: the strategy text, with the note when the intent was lowered.
    pub strategy: Option<String>,
}

pub const CATALOG_FILE: &str = "catalog.csv";
/// Where `init` saves the logo it downloads, relative to the output folder.
pub const LOGO_FILE: &str = "brand/logo.png";
const MAX_LOGO_CANDIDATES: usize = 20;

/// What the `init` agent has built so far. Everything it stores passes the same parsers
/// `generate` uses, so a draft that is accepted here always loads.
pub struct InitState {
    daily: Cents,
    currency: String,
    catalog_limit: usize,
    seen: AllowedUrls,
    business: Option<BusinessDraft>,
    catalog: Vec<CatalogDraft>,
    research: Option<ResearchDraft>,
    /// The business host without `www.`: sources there are not web research.
    site_host: String,
    /// Distinct sources outside the site the research must cite. 0 when the agent cannot search.
    web_sources: usize,
    /// `og:image` URLs of fetched pages: the only photos a catalog item may point at.
    images: AllowedUrls,
    logo_candidates: Vec<String>,
    /// Set once `init` saved a logo, relative to the output folder.
    logo: Option<String>,
    design: Option<DesignDraft>,
    /// Logo colors first, then the theme colors of fetched pages.
    colors: Vec<ColorNote>,
    /// `--focus`: the business must name a focus that holds the start URL.
    focus_required: bool,
    start_url: String,
    kept: KeptByHand,
    /// The first app of each store the site links to.
    apps: Vec<crate::input::App>,
    /// `--strategy`: what the account is for, resolved before the agent starts.
    strategy: Option<ResolvedStrategy>,
}

/// Under a `[focus]`, a product page that is none of its URLs.
fn outside_focus(b: &BusinessDraft, url: &str) -> bool {
    !b.focus.is_empty()
        && !b
            .focus
            .urls
            .iter()
            .any(|f| product_key(f) == product_key(url))
}

/// Purchase asks for sale words, which Google Ads forbids in a restricted category.
fn lowering_note(s: &ResolvedStrategy, b: &BusinessDraft) -> Option<String> {
    (s.intent == StrategyIntent::Purchase && !b.restricted.is_empty()).then(|| {
        let names: Vec<String> = b
            .restricted
            .iter()
            .map(|c| c.policy().to_lowercase())
            .collect();
        format!(
            "Intent lowered from purchase to consideration: Google Ads forbids sale words for {}.",
            names.join(", ")
        )
    })
}

fn issue_of(e: InputError) -> Issue {
    match e {
        InputError::Invalid { key, message } => Issue::error("INPUT", key, message),
        other => Issue::error("INPUT", "business", other.to_string()),
    }
}

impl InitState {
    pub fn new(start_url: &str, daily: Cents, currency: &str, catalog_limit: usize) -> Self {
        let mut seen = AllowedUrls::default();
        seen.insert(start_url);
        Self {
            daily,
            currency: currency.into(),
            catalog_limit,
            seen,
            business: None,
            catalog: Vec::new(),
            research: None,
            site_host: bare_host(start_url).unwrap_or_default(),
            web_sources: 0,
            images: AllowedUrls::default(),
            logo_candidates: Vec::new(),
            logo: None,
            design: None,
            colors: Vec::new(),
            focus_required: false,
            start_url: start_url.to_string(),
            kept: KeptByHand::default(),
            apps: Vec::new(),
            strategy: None,
        }
    }

    pub fn use_strategy(&mut self, s: ResolvedStrategy) {
        self.strategy = Some(s);
    }

    /// The product pages: the ones the task gave, else the focus pages when the agent named none,
    /// else the ones the agent picked.
    fn products_of(&self, s: &ResolvedStrategy, b: &BusinessDraft) -> Vec<String> {
        if !s.products.is_empty() {
            s.products.clone()
        } else if !b.focus.is_empty() && b.strategy.products.is_empty() {
            b.focus.urls.clone()
        } else {
            b.strategy.products.clone()
        }
    }

    pub fn strategy_products(&self) -> Vec<String> {
        match (&self.strategy, &self.business) {
            (Some(s), Some(b)) => self.products_of(s, b),
            (Some(s), None) => s.products.clone(),
            _ => Vec::new(),
        }
    }

    /// The line that tells the person `purchase` became `consideration`.
    pub fn strategy_note(&self) -> Option<String> {
        lowering_note(self.strategy.as_ref()?, self.business.as_ref()?)
    }

    fn strategy_issues(&self, b: &BusinessDraft) -> Vec<Issue> {
        let Some(s) = &self.strategy else {
            return Vec::new();
        };
        let path = "business.strategy.products";
        let given = &b.strategy.products;
        if !s.products.is_empty() {
            let mut out = Vec::new();
            if !given.is_empty() {
                let msg = "the products are set by the strategy: leave strategy.products empty";
                out.push(Issue::error("E12", path, msg));
            }
            // The agent cannot fix this by widening focus.urls: the products are not its to pick.
            if let Some(u) = s.products.iter().find(|u| outside_focus(b, u)) {
                let msg = format!(
                    "the strategy product is not a page of the focus '{}': {u}",
                    b.focus.name
                );
                out.push(Issue::error("E22", path, msg));
            }
            return out;
        }
        let mut out = Vec::new();
        for (i, u) in given.iter().enumerate() {
            let at = format!("{path}[{i}]");
            if !self.is_seen(u) {
                let msg = format!("URL was not fetched or listed in the sitemap: {u}");
                out.push(Issue::error("E07", at, msg));
            } else if outside_focus(b, u) {
                let msg = format!("not a page of the focus '{}': {u}", b.focus.name);
                out.push(Issue::error("E22", at, msg));
            }
        }
        let over = s.top.is_some_and(|t| given.len() > t as usize);
        if over || (given.is_empty() && s.top.is_some() && b.focus.is_empty()) {
            let top = s.top.unwrap_or_default();
            let msg = format!("write 1 to {top} products, got {}", given.len());
            out.push(Issue::error("E13", path, msg));
        } else if self.products_of(s, b).is_empty() {
            let msg = "strategy has no products: write strategy.products in write_business";
            out.push(Issue::error("E32", path, msg));
        }
        out
    }

    /// What `finish` checks for the strategy: every product is a catalog item.
    pub fn finish_issues(&self) -> Vec<Issue> {
        if self.strategy.is_none() || self.business.is_none() {
            return Vec::new();
        }
        let products = self.strategy_products();
        let path = "strategy.products";
        if products.is_empty() {
            let msg = "strategy has no products: write strategy.products in write_business";
            return vec![Issue::error("E32", path, msg)];
        }
        let keys: Vec<_> = self.catalog.iter().map(|c| product_key(&c.url)).collect();
        products
            .iter()
            .filter(|p| !keys.contains(&product_key(p)))
            .map(|p| {
                let msg = format!("strategy product has no catalog item: {p}");
                Issue::error("E32", path, msg)
            })
            .collect()
    }

    /// A kept `[campaigns] formats` that leaves out the app this run found: the old choice is
    /// kept, and the person should know it skips the App campaign.
    pub fn stale_formats_note(&self) -> Option<String> {
        let formats = self.kept.campaigns.as_ref()?.get("formats")?.as_array()?;
        let has_app_format = formats.iter().any(|f| f.as_str() == Some("app_installs"));
        let app = self.apps(&self.kept).into_iter().next()?;
        (!has_app_format).then(|| {
            format!(
                "kept formats leave out the app {} found on the site: add \"app_installs\" to [campaigns] formats to advertise it",
                app.id
            )
        })
    }

    /// Keeps the first app a page links to for each store: a campaign takes one store.
    pub fn note_app_links(&mut self, links: &[String]) {
        for app in links
            .iter()
            .filter_map(|l| crate::input::App::from_store_link(l))
        {
            if !self.apps.iter().any(|a| a.store == app.store) {
                self.apps.push(app);
            }
        }
    }

    /// The apps for `business.toml`, Google Play first. What the site links wins over an earlier
    /// file for its store, and a store the site does not link keeps the app written by hand.
    fn apps(&self, kept: &KeptByHand) -> Vec<crate::input::App> {
        let mut apps = kept.apps.clone();
        for app in &self.apps {
            match apps.iter_mut().find(|a| a.store == app.store) {
                Some(old) => {
                    // The goal is what a person chose for this app: a new link does not undo it.
                    let (goal, action) = (old.optimize_for, old.conversion_action.clone());
                    let same_app = old.id == app.id;
                    *old = app.clone();
                    if same_app {
                        (old.optimize_for, old.conversion_action) = (goal, action);
                    }
                }
                None => apps.push(app.clone()),
            }
        }
        apps.sort_by_key(|a| a.store != crate::input::AppStore::GooglePlay);
        apps
    }

    /// Carries hand-written parts of an earlier business.toml into the new one. A kept
    /// `guardrails.max_account_daily` below the new `budget.daily` would make the file invalid:
    /// that one key is dropped and the note says so. The rest of the table stays.
    pub fn keep(&mut self, mut kept: KeptByHand) -> Option<String> {
        let note = self.drop_cap_below_budget(&mut kept);
        self.kept = kept;
        note
    }

    fn drop_cap_below_budget(&self, kept: &mut KeptByHand) -> Option<String> {
        let table = kept.guardrails.as_mut()?.as_table_mut()?;
        let cap = match table.get("max_account_daily")? {
            toml::Value::Float(f) => *f,
            toml::Value::Integer(i) => *i as f64,
            _ => return None,
        };
        if Cents::from_f64(cap).is_some_and(|c| c >= self.daily) {
            return None;
        }
        table.remove("max_account_daily");
        if table.is_empty() {
            kept.guardrails = None;
        }
        Some(format!(
            "dropped guardrails.max_account_daily ({cap}) from the old business.toml: it is below the new budget.daily ({})",
            self.daily.format_budget(false)
        ))
    }

    pub fn require_focus(&mut self) {
        self.focus_required = true;
    }

    fn focus(&self) -> Option<&FocusDraft> {
        self.business
            .as_ref()
            .map(|b| &b.focus)
            .filter(|f| !f.is_empty())
    }

    fn focus_issues(&self, f: &FocusDraft) -> Vec<Issue> {
        let mut out = Vec::new();
        let unseen = f.urls.iter().filter(|u| !self.is_seen(u));
        out.extend(unseen.map(|u| {
            Issue::error(
                "E07",
                "business.focus.urls",
                format!("URL was not fetched or listed in the sitemap: {u}"),
            )
        }));
        let start = page_key(&self.start_url);
        let has_start = f.urls.iter().any(|u| page_key(u) == start);
        if self.focus_required && (f.name.trim().is_empty() || !has_start) {
            let msg = format!(
                "--focus needs business.focus with a name and {} in urls",
                self.start_url
            );
            out.push(Issue::error("E22", "business.focus", msg));
        }
        if self.focus_required && f.terms.is_empty() {
            let msg =
                "--focus needs business.focus.terms: the words every search about the offer has";
            out.push(Issue::error("E23", "business.focus.terms", msg));
        }
        out
    }

    /// Keeps a `theme-color` the site declares, once per color.
    pub fn note_theme_color(&mut self, page: &str, color: &str) {
        let Some(rgb) = crate::images::parse_hex(color) else {
            return;
        };
        let hex = crate::images::hex(rgb);
        if !self.colors.iter().any(|c| c.hex == hex) {
            let source = format!("theme color of {page}");
            self.colors.push(ColorNote { hex, source });
        }
    }

    /// Puts the logo colors ahead of the theme colors.
    pub fn set_logo_colors(&mut self, hexes: &[String]) {
        let mut notes: Vec<ColorNote> = hexes
            .iter()
            .map(|h| ColorNote {
                hex: h.clone(),
                source: "logo".into(),
            })
            .collect();
        notes.extend(self.colors.drain(..).filter(|c| !hexes.contains(&c.hex)));
        self.colors = notes;
    }

    pub fn set_design(&mut self, draft: DesignDraft) -> Result<(), Vec<Issue>> {
        let issues = draft.validate();
        if !issues.is_empty() {
            return Err(issues);
        }
        self.design = Some(draft);
        Ok(())
    }

    fn design_markdown(&self, business: &str) -> Option<String> {
        render_design(business, &self.colors, self.design.as_ref())
    }

    /// Records what a fetched page showed: its photo and its logo candidates.
    pub fn note_page_media(&mut self, image: &str, logos: &[String]) {
        if !image.is_empty() {
            self.images.insert(image);
        }
        for l in logos {
            if self.logo_candidates.len() < MAX_LOGO_CANDIDATES && !self.logo_candidates.contains(l)
            {
                self.logo_candidates.push(l.clone());
            }
        }
    }

    pub fn logo_candidates(&self) -> &[String] {
        &self.logo_candidates
    }

    pub fn set_logo(&mut self, rel: &str) {
        self.logo = Some(rel.to_string());
    }

    /// Makes `set_research` refuse notes that cite fewer than `n` distinct pages outside the site.
    pub fn require_web_sources(&mut self, n: usize) {
        self.web_sources = n;
    }

    fn web_source_issue(&self, draft: &ResearchDraft) -> Option<Issue> {
        let external: std::collections::BTreeSet<&str> = draft
            .opportunities
            .iter()
            .flat_map(|o| o.sources.iter())
            .filter(|u| bare_host(u).is_some_and(|h| h != self.site_host))
            .map(String::as_str)
            .collect();
        (external.len() < self.web_sources).then(|| {
            Issue::error(
                "INPUT",
                "opportunities[].sources",
                format!(
                    "cites {} of {} web pages outside the business site: search the web for demand and competition, then cite what you used",
                    external.len(),
                    self.web_sources
                ),
            )
        })
    }

    pub fn note_seen(&mut self, url: &str) {
        self.seen.insert(url);
    }

    pub fn is_seen(&self, url: &str) -> bool {
        let trimmed = url.trim_end_matches('/');
        self.seen.contains(url)
            || self.seen.contains(trimmed)
            || self.seen.contains(&format!("{trimmed}/"))
    }

    pub fn business(&self) -> Option<&BusinessDraft> {
        self.business.as_ref()
    }

    pub fn catalog_len(&self) -> usize {
        self.catalog.len()
    }

    pub fn catalog(&self) -> &[CatalogDraft] {
        &self.catalog
    }

    pub fn research(&self) -> Option<&ResearchDraft> {
        self.research.as_ref()
    }

    /// Replaces the notes. A draft with any issue changes nothing.
    pub fn set_research(&mut self, draft: ResearchDraft) -> Result<(), Vec<Issue>> {
        let mut issues = draft.validate();
        issues.extend(self.web_source_issue(&draft));
        if !issues.is_empty() {
            return Err(issues);
        }
        self.research = Some(draft);
        Ok(())
    }

    fn render_toml(
        &self,
        business: &BusinessDraft,
        complete: bool,
        kept: &KeptByHand,
    ) -> Result<String, String> {
        let apps = self.apps(kept);
        let file = OutFile {
            business,
            budget: OutBudget {
                daily: self.daily.0 as f64 / 100.0,
                currency: &self.currency,
                max_cpc: kept.max_cpc.as_ref().filter(|_| complete),
                target_cpa: kept.target_cpa.as_ref().filter(|_| complete),
                target_cpi: kept.target_cpi.as_ref().filter(|_| complete),
                target_cpa_in_app: kept.target_cpa_in_app.as_ref().filter(|_| complete),
            },
            catalog: (complete && !self.catalog.is_empty())
                .then_some(OutFileRef { file: CATALOG_FILE }),
            research: (complete && self.research.is_some()).then_some(OutFileRef {
                file: RESEARCH_FILE,
            }),
            brand: self
                .logo
                .as_deref()
                .filter(|_| complete)
                .map(|logo| OutBrand { logo }),
            design: (complete && self.design_markdown(&business.name).is_some())
                .then_some(OutFileRef { file: DESIGN_FILE }),
            focus: Some(&business.focus).filter(|f| !f.is_empty()),
            strategy: self.strategy.as_ref().map(|s| OutStrategy {
                name: &s.name,
                intent: if lowering_note(s, business).is_some() {
                    StrategyIntent::Consideration.as_str()
                } else {
                    s.intent.as_str()
                },
                products: self.products_of(s, business),
                min_share: s.min_share,
                file: STRATEGY_FILE,
            }),
            app: match apps.as_slice() {
                _ if !complete => None,
                [] => None,
                [one] => Some(OutApps::One(one)),
                many => Some(OutApps::Many(many)),
            },
            export: kept.export.as_ref().filter(|_| complete),
            campaigns: kept.campaigns.as_ref().filter(|_| complete),
            google_ads: kept.google_ads.as_ref().filter(|_| complete),
            guardrails: kept.guardrails.as_ref().filter(|_| complete),
        };
        toml::to_string(&file).map_err(|e| e.to_string())
    }

    pub fn set_business(&mut self, draft: BusinessDraft) -> Result<(), Vec<Issue>> {
        let mut issues: Vec<Issue> = draft
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| !self.is_seen(&p.url))
            .map(|(i, p)| {
                Issue::error(
                    "E07",
                    format!("business.pages[{i}].url"),
                    format!("URL was not fetched or listed in the sitemap: {}", p.url),
                )
            })
            .collect();
        issues.extend(self.focus_issues(&draft.focus));
        issues.extend(self.strategy_issues(&draft));
        let text = self
            .render_toml(&draft, false, &KeptByHand::default())
            .map_err(|m| vec![Issue::error("INPUT", "business", m)])?;
        if let Err(e) = parse_input_toml(&text) {
            issues.push(issue_of(e));
        }
        if !issues.is_empty() {
            return Err(issues);
        }
        self.business = Some(draft);
        Ok(())
    }

    pub fn add_catalog(&mut self, items: Vec<CatalogDraft>) -> Result<Added, Vec<Issue>> {
        let mut issues = Vec::new();
        let mut known: Vec<String> = self
            .catalog
            .iter()
            .filter_map(|c| page_key(&c.url))
            .collect();
        let (mut fresh, mut skipped) = (Vec::new(), 0);
        for (i, item) in items.into_iter().enumerate() {
            if !self.is_seen(&item.url) {
                issues.push(Issue::error(
                    "E07",
                    format!("items[{i}].url"),
                    format!("URL was not fetched or listed in the sitemap: {}", item.url),
                ));
                continue;
            }
            if let Some(f) = self.focus()
                && !f.urls.iter().any(|u| page_key(u) == page_key(&item.url))
            {
                issues.push(Issue::error(
                    "E22",
                    format!("items[{i}].url"),
                    format!("not a page of the focus '{}': {}", f.name, item.url),
                ));
                continue;
            }
            if !item.image.is_empty() && !self.images.contains(&item.image) {
                issues.push(Issue::error(
                    "E07",
                    format!("items[{i}].image"),
                    format!("image was not shown by a fetched page: {}", item.image),
                ));
                continue;
            }
            match page_key(&item.url) {
                Some(key) if known.contains(&key) => skipped += 1,
                Some(key) => {
                    known.push(key);
                    fresh.push(item);
                }
                None => issues.push(Issue::error(
                    "INPUT",
                    format!("items[{i}].url"),
                    "not an absolute http(s) URL",
                )),
            }
        }
        if self.catalog.len() + fresh.len() > self.catalog_limit {
            let msg = format!(
                "{} items would exceed the limit of {}",
                self.catalog.len() + fresh.len(),
                self.catalog_limit
            );
            issues.push(Issue::error("E13", "items", msg));
        }
        let mut candidate = self.catalog.clone();
        candidate.extend(fresh.iter().cloned());
        if let Err(e) = parse_catalog(catalog_csv(&candidate)?.as_bytes()) {
            issues.push(issue_of(e));
        }
        if !issues.is_empty() {
            return Err(issues);
        }
        let added = fresh.len();
        self.catalog = candidate;
        Ok(Added { added, skipped })
    }

    fn strategy_markdown(&self, business: &BusinessDraft) -> Option<String> {
        let s = self.strategy.as_ref()?;
        Some(match lowering_note(s, business) {
            Some(note) => format!("{note}\n\n{}", s.prose),
            None => s.prose.clone(),
        })
    }

    /// `business.toml`, plus `catalog.csv` and `research.md` when there is something to put in them.
    pub fn render_files(&self) -> Result<RenderedFiles, String> {
        let business = self
            .business
            .as_ref()
            .ok_or("write_business was not called")?;
        let mut toml = self.render_toml(business, true, &self.kept)?;
        // A kept part can stop fitting the new draft (a format that needs a logo the site no
        // longer has): the draft wins and the kept parts are left out.
        if parse_input_toml(&toml).is_err() {
            toml = self.render_toml(business, true, &KeptByHand::default())?;
        }
        let csv = if self.catalog.is_empty() {
            None
        } else {
            Some(
                catalog_csv(&self.catalog)
                    .map_err(|i| i.first().map(|x| x.message.clone()).unwrap_or_default())?,
            )
        };
        let research = self
            .research
            .as_ref()
            .map(|r| r.to_markdown(&business.name));
        Ok(RenderedFiles {
            toml,
            csv,
            research,
            design: self.design_markdown(&business.name),
            strategy: self.strategy_markdown(business),
        })
    }
}

fn catalog_csv(items: &[CatalogDraft]) -> Result<String, Vec<Issue>> {
    let fail = |e: String| vec![Issue::error("INPUT", "catalog", e)];
    let mut w = csv::Writer::from_writer(Vec::new());
    let photos = items.iter().any(|i| !i.image.is_empty());
    let mut header = vec!["name", "url", "category", "aliases", "third_party", "notes"];
    if photos {
        header.push("image");
    }
    w.write_record(&header).map_err(|e| fail(e.to_string()))?;
    for i in items {
        let aliases = i.aliases.join("|");
        let third = if i.third_party { "true" } else { "false" };
        let row = [
            i.name.as_str(),
            i.url.as_str(),
            i.category.as_str(),
            aliases.as_str(),
            third,
            i.notes.as_str(),
            i.image.as_str(),
        ];
        w.write_record(&row[..header.len()])
            .map_err(|e| fail(e.to_string()))?;
    }
    let bytes = w.into_inner().map_err(|e| fail(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| fail(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{parse_catalog, parse_input_toml};

    fn state() -> InitState {
        let mut s = InitState::new("https://vinellu.com", Cents(5000), "BRL", 3);
        s.note_seen("https://vinellu.com/app");
        s.note_seen("https://vinellu.com/w/alamos");
        s.note_seen("https://vinellu.com/w/luigi");
        s.note_seen("https://vinellu.com/w/cartuxa");
        s.note_seen("https://vinellu.com/w/extra");
        s
    }

    fn business() -> BusinessDraft {
        BusinessDraft {
            name: "Vinellu".into(),
            url: "https://vinellu.com".into(),
            language: "pt-BR".into(),
            locations: vec!["Brazil".into()],
            goal: "cadastros no app".into(),
            description:
                "App social de vinhos com reviews, safras e harmonização.\nMais de 170 mil rótulos."
                    .into(),
            conversion_tracking: false,
            brand_terms: vec![],
            competitors: vec!["Vivino".into()],
            avoid: vec![],
            pages: vec![PageDraft {
                name: "Baixe o app".into(),
                url: "https://vinellu.com/app".into(),
            }],
            focus: FocusDraft::default(),
            restricted: vec![crate::input::RestrictedCategory::Alcohol],
            strategy: StrategyDraft::default(),
        }
    }

    #[test]
    fn with_focus_required_the_business_names_it_and_the_catalog_stays_inside() {
        let mut s = state();
        s.require_focus();
        let errs = s.set_business(business()).unwrap_err();
        assert!(errs.iter().any(|i| i.code == "E22"), "{errs:?}");
        let mut b = business();
        b.focus = FocusDraft {
            name: "Alamos".into(),
            urls: vec!["https://vinellu.com/w/alamos".into()],
            terms: vec![],
        };
        let errs = s.set_business(b.clone()).unwrap_err();
        assert!(
            errs.iter().any(|i| i.code == "E22"),
            "the start URL must be in the focus"
        );
        assert!(errs.iter().any(|i| i.code == "E23"), "terms are required");
        b.focus.terms = vec![vec!["alamos".into()]];
        b.focus.urls.push("https://vinellu.com".into());
        s.set_business(b).unwrap();
        let errs = s
            .add_catalog(vec![item("Luigi", "https://vinellu.com/w/luigi")])
            .unwrap_err();
        assert_eq!(errs[0].code, "E22");
        s.add_catalog(vec![item("Alamos", "https://vinellu.com/w/alamos")])
            .unwrap();
        let toml = s.render_files().unwrap().toml;
        let parsed = parse_input_toml(&toml).unwrap();
        assert_eq!(parsed.focus.unwrap().name, "Alamos");
    }

    fn item(name: &str, url: &str) -> CatalogDraft {
        CatalogDraft {
            name: name.into(),
            url: url.into(),
            category: "malbec".into(),
            aliases: vec!["alamos".into(), "alamos malbec".into()],
            third_party: true,
            notes: String::new(),
            image: String::new(),
        }
    }

    fn need(products: &[&str]) -> ResolvedStrategy {
        ResolvedStrategy {
            name: "need".into(),
            intent: StrategyIntent::Purchase,
            products: products.iter().map(|p| p.to_string()).collect(),
            top: None,
            min_share: 80,
            prose: "Buyers only.".into(),
        }
    }

    fn visibility(top: u32) -> ResolvedStrategy {
        ResolvedStrategy {
            name: "visibility".into(),
            intent: StrategyIntent::Discovery,
            products: vec![],
            top: Some(top),
            min_share: 50,
            prose: String::new(),
        }
    }

    fn with_products(urls: &[&str]) -> BusinessDraft {
        let mut b = business();
        b.strategy.products = urls.iter().map(|u| u.to_string()).collect();
        b
    }

    #[test]
    fn a_strategy_with_products_needs_them_in_the_catalog() {
        let mut s = state();
        s.note_seen("https://vinellu.com/a");
        s.use_strategy(need(&["https://www.vinellu.com/a/"]));
        s.set_business(business()).unwrap();
        assert_eq!(s.finish_issues()[0].code, "E32");
        s.add_catalog(vec![item("A", "https://vinellu.com/a")])
            .unwrap();
        assert!(s.finish_issues().is_empty());
    }

    #[test]
    fn with_top_the_agent_writes_at_most_top_products() {
        let mut s = state();
        s.use_strategy(visibility(2));
        let three = with_products(&[
            "https://vinellu.com/w/alamos",
            "https://vinellu.com/w/luigi",
            "https://vinellu.com/w/cartuxa",
        ]);
        let errs = s.set_business(three).unwrap_err();
        assert!(errs.iter().any(|i| i.code == "E13"), "{errs:?}");
        assert!(s.business().is_none());
        let none = s.set_business(business()).unwrap_err();
        assert!(none.iter().any(|i| i.code == "E13"), "{none:?}");
        let two = with_products(&[
            "https://vinellu.com/w/alamos",
            "https://vinellu.com/w/luigi",
        ]);
        s.set_business(two).unwrap();
    }

    #[test]
    fn products_must_be_seen_and_inside_the_focus() {
        let mut s = state();
        s.use_strategy(visibility(2));
        let errs = s
            .set_business(with_products(&["https://vinellu.com/nope"]))
            .unwrap_err();
        assert_eq!(errs[0].code, "E07");
        assert_eq!(errs[0].path, "business.strategy.products[0]");
        let mut b = with_products(&["https://vinellu.com/w/luigi"]);
        b.focus = FocusDraft {
            name: "Alamos".into(),
            urls: vec!["https://vinellu.com/w/alamos".into()],
            terms: vec![],
        };
        let errs = s.set_business(b).unwrap_err();
        assert!(errs.iter().any(|i| i.code == "E22"), "{errs:?}");
    }

    #[test]
    fn given_products_leave_the_draft_list_empty() {
        let mut s = state();
        s.use_strategy(need(&["https://vinellu.com/w/alamos"]));
        let errs = s
            .set_business(with_products(&["https://vinellu.com/w/luigi"]))
            .unwrap_err();
        assert_eq!(errs[0].code, "E12");
    }

    #[test]
    fn a_given_product_outside_the_focus_is_an_e22_at_the_products_path() {
        let mut s = state();
        s.use_strategy(need(&["https://vinellu.com/w/luigi"]));
        let mut b = business();
        b.focus = FocusDraft {
            name: "Alamos".into(),
            urls: vec!["https://vinellu.com/w/alamos".into()],
            terms: vec![],
        };
        let errs = s.set_business(b).unwrap_err();
        let e22 = errs.iter().find(|i| i.code == "E22").expect("E22");
        assert_eq!(e22.path, "business.strategy.products");
    }

    #[test]
    fn with_focus_and_no_products_the_focus_pages_are_the_products() {
        let mut s = state();
        s.require_focus();
        s.use_strategy(visibility(2));
        let mut b = business();
        b.focus = FocusDraft {
            name: "Vinellu".into(),
            urls: vec!["https://vinellu.com".into()],
            terms: vec![vec!["vinellu".into()]],
        };
        s.set_business(b).unwrap();
        assert_eq!(s.strategy_products(), vec!["https://vinellu.com"]);
    }

    #[test]
    fn purchase_is_lowered_under_a_restricted_policy() {
        let mut s = state();
        s.note_seen("https://vinellu.com/a");
        s.use_strategy(need(&["https://vinellu.com/a"]));
        s.set_business(business()).unwrap();
        s.add_catalog(vec![item("A", "https://vinellu.com/a")])
            .unwrap();
        let files = s.render_files().unwrap();
        let parsed = parse_input_toml(&files.toml).unwrap();
        assert_eq!(
            parsed.strategy.unwrap().intent,
            StrategyIntent::Consideration
        );
        let line = "Intent lowered from purchase to consideration: Google Ads forbids sale words for alcohol.";
        let text = files.strategy.unwrap();
        assert!(
            text.starts_with(&format!("{line}\n\nBuyers only.")),
            "{text}"
        );
        assert_eq!(s.strategy_note().as_deref(), Some(line));
    }

    #[test]
    fn without_a_restricted_policy_purchase_stays() {
        let mut s = state();
        s.use_strategy(need(&["https://vinellu.com/w/alamos"]));
        let mut b = business();
        b.restricted = vec![];
        s.set_business(b).unwrap();
        let files = s.render_files().unwrap();
        let parsed = parse_input_toml(&files.toml).unwrap();
        assert_eq!(parsed.strategy.unwrap().intent, StrategyIntent::Purchase);
        assert_eq!(files.strategy.as_deref(), Some("Buyers only."));
        assert_eq!(s.strategy_note(), None);
    }

    #[test]
    fn without_strategy_nothing_changes() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let files = s.render_files().unwrap();
        assert!(!files.toml.contains("[strategy]"));
        assert_eq!(files.strategy, None);
        assert!(s.finish_issues().is_empty());
    }

    #[test]
    fn an_item_photo_must_come_from_a_fetched_page_and_reaches_the_csv() {
        let mut s = state();
        let mut a = item("Alamos", "https://vinellu.com/w/alamos");
        a.image = "https://cdn.vinellu.com/alamos.jpg".into();
        let errs = s.add_catalog(vec![a.clone()]).unwrap_err();
        assert_eq!(errs[0].path, "items[0].image");
        s.note_page_media("https://cdn.vinellu.com/alamos.jpg", &[]);
        s.add_catalog(vec![a, item("Luigi", "https://vinellu.com/w/luigi")])
            .unwrap();
        s.set_business(business()).unwrap();
        let csv = s.render_files().unwrap().csv.unwrap();
        let parsed = parse_catalog(csv.as_bytes()).unwrap();
        assert_eq!(
            parsed[0].image.as_deref(),
            Some("https://cdn.vinellu.com/alamos.jpg")
        );
        assert_eq!(parsed[1].image, None);
    }

    #[test]
    fn a_saved_logo_becomes_the_brand_table() {
        let mut s = state();
        s.set_business(business()).unwrap();
        assert!(!s.render_files().unwrap().toml.contains("[brand]"));
        s.note_page_media(
            "",
            &[
                "https://vinellu.com/a.png".into(),
                "https://vinellu.com/a.png".into(),
            ],
        );
        assert_eq!(s.logo_candidates().len(), 1);
        s.set_logo(LOGO_FILE);
        let toml = s.render_files().unwrap().toml;
        assert!(
            toml.contains("[brand]\nlogo = \"brand/logo.png\""),
            "{toml}"
        );
        assert_eq!(
            parse_input_toml(&toml).unwrap().logo_file.as_deref(),
            Some(LOGO_FILE)
        );
    }

    #[test]
    fn start_url_is_always_a_known_url() {
        let s = InitState::new("https://vinellu.com", Cents(5000), "BRL", 10);
        assert!(s.is_seen("https://vinellu.com/"));
        assert!(!s.is_seen("https://vinellu.com/other"));
    }

    #[test]
    fn a_valid_business_is_accepted() {
        let mut s = state();
        assert_eq!(s.set_business(business()), Ok(()));
        assert!(s.business().is_some());
    }

    const PLAY: &str = "https://play.google.com/store/apps/details?id=com.vinellu.app";
    const APPLE: &str = "https://apps.apple.com/br/app/vinellu/id6751919708";

    fn rendered_apps(s: &InitState) -> (String, Vec<(crate::input::AppStore, String)>) {
        let toml = s.render_files().unwrap().toml;
        let apps = parse_input_toml(&toml)
            .unwrap()
            .apps
            .into_iter()
            .map(|a| (a.store, a.id))
            .collect();
        (toml, apps)
    }

    #[test]
    fn links_to_both_stores_become_an_app_each() {
        use crate::input::AppStore::{AppStore, GooglePlay};
        let mut s = state();
        s.set_business(business()).unwrap();
        s.note_app_links(&[APPLE.to_string(), PLAY.to_string()]);
        let (toml, apps) = rendered_apps(&s);
        assert_eq!(
            apps,
            [
                (GooglePlay, "com.vinellu.app".to_string()),
                (AppStore, "6751919708".to_string())
            ]
        );
        assert!(toml.contains("[[app]]"), "{toml}");
    }

    #[test]
    fn the_first_link_of_a_store_wins_and_one_app_stays_a_table() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let other = "https://play.google.com/store/apps/details?id=com.other.app";
        s.note_app_links(&[PLAY.to_string(), other.to_string()]);
        let (toml, apps) = rendered_apps(&s);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].1, "com.vinellu.app");
        assert!(
            toml.contains("[app]") && !toml.contains("[[app]]"),
            "{toml}"
        );
    }

    #[test]
    fn force_keeps_a_hand_written_app_per_store() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let old = "[[app]]\nstore = \"google_play\"\nid = \"com.vinellu.app\"\n\n[[app]]\nstore = \"app_store\"\nid = \"6751919708\"\n";
        s.keep(KeptByHand::from_toml(old));
        assert_eq!(rendered_apps(&s).1.len(), 2);
        // The site links only Google Play: the iOS app written by hand stays.
        s.note_app_links(&[PLAY.to_string()]);
        assert_eq!(rendered_apps(&s).1.len(), 2);
    }

    #[test]
    fn the_generated_toml_round_trips_through_the_real_parser() {
        let mut s = state();
        s.set_business(business()).unwrap();
        s.add_catalog(vec![item("Alamos Malbec", "https://vinellu.com/w/alamos")])
            .unwrap();
        let RenderedFiles { toml, csv, .. } = s.render_files().unwrap();
        let parsed = parse_input_toml(&toml).unwrap();
        assert_eq!(parsed.business.name, "Vinellu");
        assert_eq!(parsed.business.description, business().description);
        assert_eq!(parsed.business.competitors, ["Vivino"]);
        assert_eq!(parsed.business.pages[0].url, "https://vinellu.com/app");
        assert_eq!(parsed.budget.daily, Cents(5000));
        assert_eq!(parsed.budget.currency, "BRL");
        assert_eq!(parsed.catalog_file.as_deref(), Some("catalog.csv"));
        let items = parse_catalog(csv.unwrap().as_bytes()).unwrap();
        assert_eq!(items[0].aliases, ["alamos", "alamos malbec"]);
        assert!(items[0].third_party);
    }

    #[test]
    fn without_catalog_items_there_is_no_csv_and_no_catalog_key() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let RenderedFiles { toml, csv, .. } = s.render_files().unwrap();
        assert!(csv.is_none());
        assert_eq!(parse_input_toml(&toml).unwrap().catalog_file, None);
    }

    #[test]
    fn business_errors_name_the_toml_key() {
        let mut s = state();
        let mut b = business();
        b.locations = vec![];
        let err = s.set_business(b).unwrap_err();
        assert_eq!(err[0].path, "business.locations");
        let mut b = business();
        b.description = "curto".into();
        assert_eq!(
            s.set_business(b).unwrap_err()[0].path,
            "business.description"
        );
    }

    #[test]
    fn page_urls_must_have_been_seen_in_this_run() {
        let mut s = state();
        let mut b = business();
        b.pages = vec![PageDraft {
            name: "Inventada".into(),
            url: "https://vinellu.com/inventada".into(),
        }];
        let err = s.set_business(b).unwrap_err();
        assert!(err.iter().any(|i| i.code == "E07"), "{err:?}");
    }

    #[test]
    fn a_failed_business_keeps_the_previous_one() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let mut bad = business();
        bad.name = String::new();
        assert!(s.set_business(bad).is_err());
        assert_eq!(s.business().unwrap().name, "Vinellu");
    }

    #[test]
    fn catalog_items_need_seen_urls_and_valid_rows() {
        let mut s = state();
        let err = s
            .add_catalog(vec![item("Fantasma", "https://vinellu.com/w/fantasma")])
            .unwrap_err();
        assert!(err.iter().any(|i| i.code == "E07"));
        let err = s
            .add_catalog(vec![item("", "https://vinellu.com/w/alamos")])
            .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(s.catalog_len(), 0, "nothing is added when any item is bad");
    }

    #[test]
    fn duplicate_urls_are_skipped_not_errors() {
        let mut s = state();
        assert_eq!(
            s.add_catalog(vec![item("Alamos", "https://vinellu.com/w/alamos")])
                .unwrap(),
            Added {
                added: 1,
                skipped: 0
            }
        );
        let again = s
            .add_catalog(vec![
                item("Alamos Malbec", "https://vinellu.com/w/alamos/"),
                item("Luigi", "https://vinellu.com/w/luigi"),
            ])
            .unwrap();
        assert_eq!(
            again,
            Added {
                added: 1,
                skipped: 1
            }
        );
        assert_eq!(s.catalog_len(), 2);
    }

    #[test]
    fn the_catalog_limit_is_enforced() {
        let mut s = state();
        s.add_catalog(vec![
            item("A", "https://vinellu.com/w/alamos"),
            item("B", "https://vinellu.com/w/luigi"),
            item("C", "https://vinellu.com/w/cartuxa"),
        ])
        .unwrap();
        let err = s
            .add_catalog(vec![item("D", "https://vinellu.com/w/extra")])
            .unwrap_err();
        assert!(err.iter().any(|i| i.code == "E13"), "{err:?}");
        assert_eq!(s.catalog_len(), 3);
    }

    fn research() -> ResearchDraft {
        ResearchDraft {
            summary: "A social app for wine lovers. People rate labels and follow friends.".into(),
            opportunities: vec![],
            open_questions: vec![],
        }
    }

    fn research_citing(sources: &[&str]) -> ResearchDraft {
        let mut r = research();
        r.opportunities = vec![super::super::Opportunity {
            name: "Items by name".into(),
            intent: "catalog".into(),
            searches: vec!["item review".into()],
            demand: "high".into(),
            competition: "low".into(),
            evidence: "Bestsellers are searched by name.".into(),
            sources: sources.iter().map(|s| s.to_string()).collect(),
            names_checked: 0,
            names_found: 0,
        }];
        r
    }

    #[test]
    fn with_web_search_the_research_must_cite_the_web() {
        let mut s = state();
        s.require_web_sources(3);
        let err = s
            .set_research(research_citing(&[
                "https://vinellu.com/vinhos",
                "https://www.vinellu.com/app",
                "https://example.com/ranking",
                "https://example.com/ranking",
            ]))
            .unwrap_err();
        assert_eq!(err[0].path, "opportunities[].sources");
        assert!(err[0].message.contains("1 of 3"), "{}", err[0].message);
        assert!(s.research().is_none());
        let ok = research_citing(&[
            "https://example.com/ranking",
            "https://news.example.org/top",
            "https://shop.example.net/bestsellers",
        ]);
        assert_eq!(s.set_research(ok), Ok(()));
    }

    #[test]
    fn without_web_search_site_sources_are_enough() {
        let mut s = state();
        assert_eq!(
            s.set_research(research_citing(&["https://vinellu.com/vinhos"])),
            Ok(())
        );
    }

    #[test]
    fn research_is_validated_and_a_bad_one_keeps_the_previous() {
        let mut s = state();
        assert_eq!(s.set_research(research()), Ok(()));
        let mut bad = research();
        bad.summary = "short".into();
        let err = s.set_research(bad).unwrap_err();
        assert_eq!(err[0].path, "summary");
        assert_eq!(s.research(), Some(&research()));
    }

    #[test]
    fn research_becomes_a_markdown_file_the_input_loader_points_at() {
        let mut s = state();
        s.set_business(business()).unwrap();
        s.set_research(research()).unwrap();
        let RenderedFiles {
            toml, research: md, ..
        } = s.render_files().unwrap();
        assert_eq!(
            parse_input_toml(&toml).unwrap().research_file.as_deref(),
            Some("research.md")
        );
        assert!(md.unwrap().starts_with("# Research: Vinellu"));
    }

    #[test]
    fn without_research_there_is_no_research_key() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let RenderedFiles {
            toml, research: md, ..
        } = s.render_files().unwrap();
        assert_eq!(parse_input_toml(&toml).unwrap().research_file, None);
        assert!(md.is_none());
    }

    #[test]
    fn colors_and_the_design_draft_become_design_md() {
        let mut s = state();
        s.set_business(business()).unwrap();
        assert!(s.render_files().unwrap().design.is_none());
        s.note_theme_color("https://vinellu.com", "#ad1457");
        s.note_theme_color("https://vinellu.com/app", "#AD1457");
        s.note_theme_color("https://vinellu.com", "not a color");
        s.set_logo_colors(&["#F0476A".into(), "#AD1457".into()]);
        let RenderedFiles { toml, design, .. } = s.render_files().unwrap();
        let md = design.unwrap();
        assert!(
            md.contains("- Pink #F0476A: logo\n- Dark pink #AD1457: logo\n"),
            "{md}"
        );
        assert!(toml.contains("[design]\nfile = \"DESIGN.md\""), "{toml}");
        let bad = DesignDraft {
            style: String::new(),
            imagery: String::new(),
            voice: String::new(),
            avoid: vec![],
        };
        assert!(s.set_design(bad).is_err());
    }

    #[test]
    fn the_restricted_decision_is_written_even_when_empty() {
        let mut s = state();
        let mut b = business();
        b.restricted = vec![];
        s.set_business(b).unwrap();
        let toml = s.render_files().unwrap().toml;
        assert!(toml.contains("restricted = []"), "{toml}");
        let mut s = state();
        s.set_business(business()).unwrap();
        let toml = s.render_files().unwrap().toml;
        assert!(toml.contains("restricted = [\"alcohol\"]"), "{toml}");
        assert_eq!(
            parse_input_toml(&toml).unwrap().business.restricted,
            [crate::input::RestrictedCategory::Alcohol]
        );
    }

    #[test]
    fn rendering_needs_a_business() {
        assert!(state().render_files().is_err());
    }

    #[test]
    fn aliases_with_pipes_and_commas_survive_the_csv() {
        let mut s = state();
        s.set_business(business()).unwrap();
        let mut it = item("Casa, Vinho & Cia", "https://vinellu.com/w/alamos");
        it.notes = "tem \"aspas\", vírgula".into();
        s.add_catalog(vec![it]).unwrap();
        let RenderedFiles { csv, .. } = s.render_files().unwrap();
        let items = parse_catalog(csv.unwrap().as_bytes()).unwrap();
        assert_eq!(items[0].name, "Casa, Vinho & Cia");
        assert_eq!(items[0].notes, "tem \"aspas\", vírgula");
    }
}
