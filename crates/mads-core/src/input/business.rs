use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

use super::{
    CatalogItem, STRATEGY_MAX_CHARS, Strategy, StrategyIntent, normalize_url, page_key,
    parse_catalog, strategy::product_key,
};
use crate::{
    google::{CampaignKind, KEYWORD_FORBIDDEN, KEYWORD_WORDS, Keyword, MatchType, normalize},
    money::Cents,
};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum InputError {
    #[error("{key}: {message}")]
    Invalid { key: String, message: String },
    #[error("{0}")]
    Parse(String),
    #[error("{0}")]
    Io(String),
}

pub(crate) fn invalid(key: &str, message: impl Into<String>) -> InputError {
    InputError::Invalid {
        key: key.into(),
        message: message.into(),
    }
}

/// Research notes reach every plan prompt, so they stay short enough to be cheap.
pub const RESEARCH_MAX_CHARS: usize = 20_000;
/// DESIGN.md goes into every image brief prompt.
pub const DESIGN_MAX_CHARS: usize = 8_000;

const DEFAULT_URL_SUFFIX: &str = "utm_source=google&utm_medium=cpc&utm_campaign={mads_campaign}&utm_content={adgroupid}&utm_term={keyword}";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    business: RawBusiness,
    budget: RawBudget,
    #[serde(default)]
    export: RawExport,
    catalog: Option<RawCatalog>,
    research: Option<RawResearch>,
    brand: Option<RawBrand>,
    campaigns: Option<RawCampaigns>,
    design: Option<RawResearch>,
    focus: Option<RawFocus>,
    strategy: Option<RawStrategy>,
    #[serde(default, deserialize_with = "apps_or_one")]
    app: Vec<App>,
    #[serde(default)]
    google_ads: RawGoogleAds,
    #[serde(default)]
    guardrails: RawGuardrails,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFocus {
    name: String,
    urls: Vec<String>,
    #[serde(default)]
    terms: Vec<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStrategy {
    name: String,
    intent: StrategyIntent,
    products: Vec<String>,
    min_share: u8,
    file: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBusiness {
    name: String,
    url: String,
    language: String,
    locations: Vec<String>,
    goal: String,
    description: String,
    #[serde(default)]
    conversion_tracking: bool,
    brand_terms: Option<Vec<String>>,
    #[serde(default)]
    competitors: Vec<String>,
    #[serde(default)]
    avoid: Vec<String>,
    #[serde(default)]
    third_party_terms: Vec<String>,
    #[serde(default)]
    pages: Vec<RawPage>,
    #[serde(default)]
    restricted: Vec<RestrictedCategory>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPage {
    name: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBudget {
    daily: f64,
    currency: String,
    max_cpc: Option<f64>,
    target_cpa: Option<f64>,
    target_cpi: Option<f64>,
    target_cpa_in_app: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawExport {
    status: Option<ExportStatus>,
    url_suffix: Option<String>,
    eu_political_ads: Option<bool>,
    decimal_comma: Option<bool>,
}

/// `lock_budget` is a list of names (hold the live budget) or a table of name to daily budget.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawLockBudget {
    Names(Vec<String>),
    Values(BTreeMap<String, f64>),
}

impl Default for RawLockBudget {
    fn default() -> Self {
        Self::Names(Vec::new())
    }
}

/// Optional `[guardrails]`: limits `mads optimize` may not cross.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawGuardrails {
    max_account_daily: Option<f64>,
    #[serde(default)]
    no_budget_increase: Vec<String>,
    #[serde(default)]
    lock_budget: RawLockBudget,
    #[serde(default)]
    lock_final_urls: bool,
    #[serde(default)]
    final_url_allow: Vec<String>,
    #[serde(default)]
    final_url_set: BTreeMap<String, String>,
    #[serde(default)]
    lock_networks: bool,
    #[serde(default)]
    rewrite_only_on_findings: bool,
}

/// Optional account details for the drive-folder Editor files.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawGoogleAds {
    #[serde(default)]
    customer_id: String,
    #[serde(default)]
    tracking_template: String,
    #[serde(default)]
    devices: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    app_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalog {
    file: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawResearch {
    file: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBrand {
    logo: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCampaigns {
    formats: Option<Vec<CampaignKind>>,
    #[serde(default)]
    negatives: Vec<RawNegative>,
}

/// One `[campaigns] negatives` entry. Phrase unless `match = "exact"`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNegative {
    text: String,
    #[serde(rename = "match")]
    match_type: Option<MatchType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportStatus {
    Paused,
    Enabled,
}

impl ExportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ExportStatus::Paused => "Paused",
            ExportStatus::Enabled => "Enabled",
        }
    }
}

/// Store of the app an `app_installs` campaign promotes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppStore {
    GooglePlay,
    AppStore,
}

impl AppStore {
    /// The value `business.toml` and the plan use for this store.
    pub fn key(self) -> &'static str {
        match self {
            AppStore::GooglePlay => "google_play",
            AppStore::AppStore => "app_store",
        }
    }
}

/// What an App campaign asks Google to optimize for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppGoal {
    /// App installs, the default.
    #[default]
    Installs,
    /// An action inside the app, such as a sign-up. `App::conversion_action` names it.
    InAppActions,
}

impl AppGoal {
    fn is_installs(&self) -> bool {
        *self == AppGoal::Installs
    }
}

/// `[app]`: the app an `app_installs` campaign promotes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub store: AppStore,
    /// Package name on Google Play (`com.example.app`), numeric id on the App Store.
    pub id: String,
    /// What the campaigns of this app optimize for. Installs when the file says nothing.
    #[serde(default, skip_serializing_if = "AppGoal::is_installs")]
    pub optimize_for: AppGoal,
    /// Name of the in-app conversion action in Google Ads. Set exactly when `optimize_for` is
    /// `in_app_actions`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conversion_action: String,
}

impl App {
    /// An app that optimizes for installs.
    pub fn installs(store: AppStore, id: impl Into<String>) -> App {
        App {
            store,
            id: id.into(),
            optimize_for: AppGoal::Installs,
            conversion_action: String::new(),
        }
    }

    /// The store page, which app ads link to.
    pub fn store_url(&self) -> String {
        match self.store {
            AppStore::GooglePlay => {
                format!("https://play.google.com/store/apps/details?id={}", self.id)
            }
            AppStore::AppStore => format!("https://apps.apple.com/app/id{}", self.id),
        }
    }

    /// The `App campaign store` value Google Ads Editor writes.
    pub fn store_label(&self) -> &'static str {
        match self.store {
            AppStore::GooglePlay => "Google Play",
            AppStore::AppStore => "iTunes",
        }
    }
}

impl App {
    /// The app a store link points at: `play.google.com/store/apps/details?id=…` or
    /// `apps.apple.com/…/id<digits>`. None for any other link.
    pub fn from_store_link(link: &str) -> Option<App> {
        let url = url::Url::parse(link).ok()?;
        match url.host_str()? {
            "play.google.com" if url.path().starts_with("/store/apps/details") => {
                let id = url.query_pairs().find(|(k, _)| k == "id")?.1.to_string();
                check_app(Some(App::installs(AppStore::GooglePlay, id))).ok()?
            }
            "apps.apple.com" | "itunes.apple.com" => {
                let last = url.path_segments()?.next_back()?;
                let id = last.strip_prefix("id")?.to_string();
                check_app(Some(App::installs(AppStore::AppStore, id))).ok()?
            }
            _ => None,
        }
    }
}

/// The app of `store`, or the only app when no store is named.
fn find_app(apps: &[App], store: Option<AppStore>) -> Option<&App> {
    match (store, apps) {
        (Some(store), _) => apps.iter().find(|a| a.store == store),
        (None, [only]) => Some(only),
        (None, _) => None,
    }
}

impl Input {
    /// The app a campaign promotes. `None` when `store` is not among the apps, or when no store is
    /// named and there are two apps.
    pub fn app_for(&self, store: Option<AppStore>) -> Option<&App> {
        find_app(&self.apps, store)
    }
}

impl InputFile {
    /// See [`Input::app_for`].
    pub fn app_for(&self, store: Option<AppStore>) -> Option<&App> {
        find_app(&self.apps, store)
    }
}

/// `[app]` is one app, `[[app]]` a list, and an older `workspace.json` has `null` or one object.
fn apps_or_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<App>, D::Error> {
    use serde::de::{
        self, Deserialize, value::MapAccessDeserializer, value::SeqAccessDeserializer,
    };

    struct Apps;
    impl<'de> de::Visitor<'de> for Apps {
        type Value = Vec<App>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an app, or a list of apps")
        }
        fn visit_unit<E: de::Error>(self) -> Result<Vec<App>, E> {
            Ok(Vec::new())
        }
        fn visit_none<E: de::Error>(self) -> Result<Vec<App>, E> {
            Ok(Vec::new())
        }
        fn visit_some<D2: serde::Deserializer<'de>>(self, d: D2) -> Result<Vec<App>, D2::Error> {
            d.deserialize_any(Apps)
        }
        fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Vec<App>, A::Error> {
            Ok(vec![App::deserialize(MapAccessDeserializer::new(map))?])
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Vec<App>, A::Error> {
            Vec::deserialize(SeqAccessDeserializer::new(seq))
        }
    }
    d.deserialize_any(Apps)
}

/// Apps from `--app <store>=<id>` flags, for example `app_store=6751919708`. A flag replaces the
/// apps of a file, so the list is checked like a `business.toml` one.
pub fn apps_from_specs(specs: &[String]) -> Result<Vec<App>, InputError> {
    let apps = specs
        .iter()
        .map(|spec| {
            let (store, id) = spec
                .split_once('=')
                .ok_or_else(|| invalid("app.store", format!("'{spec}' needs <store>=<id>")))?;
            let store = match store {
                "google_play" => AppStore::GooglePlay,
                "app_store" => AppStore::AppStore,
                other => {
                    let msg = format!("unknown store '{other}', use google_play or app_store");
                    return Err(invalid("app.store", msg));
                }
            };
            Ok(App::installs(store, id))
        })
        .collect::<Result<Vec<_>, InputError>>()?;
    check_apps(apps)
}

/// Every app must be valid, and a store has one app.
fn check_apps(apps: Vec<App>) -> Result<Vec<App>, InputError> {
    let mut out: Vec<App> = Vec::new();
    for app in apps {
        if out.iter().any(|a| a.store == app.store) {
            let msg =
                "one app per store: a second app of the same store cannot have its own campaign";
            return Err(invalid("app.store", msg));
        }
        out.extend(check_app(Some(app))?);
    }
    Ok(out)
}

fn check_app(app: Option<App>) -> Result<Option<App>, InputError> {
    let Some(mut a) = app else {
        return Ok(None);
    };
    let ok = match a.store {
        AppStore::GooglePlay => {
            a.id.contains('.')
                && a.id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        }
        AppStore::AppStore => !a.id.is_empty() && a.id.chars().all(|c| c.is_ascii_digit()),
    };
    if !ok {
        let msg =
            "Google Play takes a package name such as com.example.app, the App Store a numeric id";
        return Err(invalid("app.id", msg));
    }
    a.conversion_action = a.conversion_action.trim().to_string();
    match (a.optimize_for, a.conversion_action.is_empty()) {
        (AppGoal::InAppActions, true) => {
            let msg = "optimize_for = \"in_app_actions\" needs the conversion action's name";
            Err(invalid("app.conversion_action", msg))
        }
        (AppGoal::Installs, false) => {
            let msg = "only used with optimize_for = \"in_app_actions\"";
            Err(invalid("app.conversion_action", msg))
        }
        _ => Ok(Some(a)),
    }
}

/// The one offer an account advertises, such as a route or a product line. Every final URL is one of `urls`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Focus {
    pub name: String,
    pub urls: Vec<String>,
    /// Groups of words that make a search about the focus. Every keyword has one word of each group.
    #[serde(default)]
    pub terms: Vec<Vec<String>>,
}

const FOCUS_MAX_URLS: usize = 10;
const FOCUS_MAX_GROUPS: usize = 5;
const FOCUS_MAX_TERMS: usize = 10;

fn check_focus_terms(groups: &[Vec<String>]) -> Result<(), InputError> {
    let key = "focus.terms";
    if groups.len() > FOCUS_MAX_GROUPS {
        return Err(invalid(key, format!("at most {FOCUS_MAX_GROUPS} groups")));
    }
    for (i, g) in groups.iter().enumerate() {
        if g.is_empty() || g.len() > FOCUS_MAX_TERMS {
            let msg = format!("group {i} needs 1 to {FOCUS_MAX_TERMS} terms");
            return Err(invalid(key, msg));
        }
        check_list(&format!("{key}[{i}]"), g)?;
    }
    Ok(())
}

fn check_focus(raw: Option<RawFocus>) -> Result<Option<Focus>, InputError> {
    let Some(f) = raw else {
        return Ok(None);
    };
    check_len("focus.name", &f.name, 1, 80)?;
    if f.urls.is_empty() || f.urls.len() > FOCUS_MAX_URLS {
        return Err(invalid(
            "focus.urls",
            format!("1 to {FOCUS_MAX_URLS} URLs, got {}", f.urls.len()),
        ));
    }
    if let Some(bad) = f.urls.iter().find(|u| normalize_url(u).is_none()) {
        return Err(invalid(
            "focus.urls",
            format!("not an absolute http(s) URL: {bad}"),
        ));
    }
    check_focus_terms(&f.terms)?;
    Ok(Some(Focus {
        name: f.name,
        urls: f.urls,
        terms: f.terms,
    }))
}

const STRATEGY_MAX_PRODUCTS: usize = 50;

/// 1 to 50 http(s) URLs, and with `[focus]` each one a page of it.
fn check_strategy_products(products: &[String], focus: Option<&Focus>) -> Result<(), InputError> {
    let key = "strategy.products";
    if products.is_empty() || products.len() > STRATEGY_MAX_PRODUCTS {
        let msg = format!("1 to {STRATEGY_MAX_PRODUCTS} URLs, got {}", products.len());
        return Err(invalid(key, msg));
    }
    if let Some(bad) = products.iter().find(|u| normalize_url(u).is_none()) {
        return Err(invalid(key, format!("not an absolute http(s) URL: {bad}")));
    }
    let Some(f) = focus else {
        return Ok(());
    };
    let pages: Vec<_> = f.urls.iter().map(|u| product_key(u)).collect();
    match products.iter().find(|p| !pages.contains(&product_key(p))) {
        Some(bad) => Err(invalid(key, format!("not one of the [focus] urls: {bad}"))),
        None => Ok(()),
    }
}

fn check_strategy(
    raw: Option<RawStrategy>,
    business: &Business,
    focus: Option<&Focus>,
) -> Result<(Option<Strategy>, Option<String>), InputError> {
    let Some(r) = raw else {
        return Ok((None, None));
    };
    check_len("strategy.name", &r.name, 1, 80)?;
    check_strategy_products(&r.products, focus)?;
    if r.min_share > 100 {
        return Err(invalid(
            "strategy.min_share",
            "min_share is a percentage, 0 to 100",
        ));
    }
    if r.intent == StrategyIntent::Purchase && !business.restricted.is_empty() {
        return Err(invalid(
            "strategy.intent",
            "Google Ads forbids sale words for restricted categories: use consideration",
        ));
    }
    let strategy = Strategy {
        name: r.name,
        intent: r.intent,
        products: r.products,
        min_share: r.min_share,
        prose: String::new(),
    };
    Ok((Some(strategy), r.file))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Business {
    pub name: String,
    pub url: String,
    pub language: String,
    pub locations: Vec<String>,
    pub goal: String,
    pub description: String,
    pub conversion_tracking: bool,
    pub brand_terms: Vec<String>,
    pub competitors: Vec<String>,
    pub avoid: Vec<String>,
    /// Third party product names ads may cite. They get W01 like competitors do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub third_party_terms: Vec<String>,
    pub pages: Vec<Page>,
    /// Google Ads restricted content categories the business falls in. Empty: none.
    #[serde(default)]
    pub restricted: Vec<RestrictedCategory>,
}

/// A category of Google Ads' restricted content policy. Ads and keywords in it face extra review,
/// country rules and automatic disapprovals.
// No doc comments on the variants: schemars would turn them into a `oneOf` some providers reject.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RestrictedCategory {
    Alcohol,
    Gambling,
    Healthcare,
    FinancialServices,
    Political,
    SexualContent,
}

impl RestrictedCategory {
    pub const ALL: [RestrictedCategory; 6] = [
        RestrictedCategory::Alcohol,
        RestrictedCategory::Gambling,
        RestrictedCategory::Healthcare,
        RestrictedCategory::FinancialServices,
        RestrictedCategory::Political,
        RestrictedCategory::SexualContent,
    ];

    /// The policy's name in Google Ads help.
    pub fn policy(self) -> &'static str {
        match self {
            RestrictedCategory::Alcohol => "Alcohol",
            RestrictedCategory::Gambling => "Gambling and games",
            RestrictedCategory::Healthcare => "Healthcare and medicines",
            RestrictedCategory::FinancialServices => "Financial services",
            RestrictedCategory::Political => "Political content",
            RestrictedCategory::SexualContent => "Sexual content",
        }
    }
}

impl Business {
    /// `pt-BR` becomes `pt`; this is what the CSV `Language` column carries.
    pub fn language_primary(&self) -> &str {
        self.language.split('-').next().unwrap_or(&self.language)
    }

    /// Every location in one cell. `;` separates them because a Google canonical name carries
    /// commas (`Sao Paulo,State of Sao Paulo,Brazil`).
    pub fn locations_cell(&self) -> String {
        self.locations.join(";")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub daily: Cents,
    pub currency: String,
    pub max_cpc: Option<Cents>,
    /// Most the advertiser pays for one conversion. The plan judges campaigns against it.
    #[serde(default)]
    pub target_cpa: Option<Cents>,
    /// Most the advertiser pays for one app install. `target_cpa` stands for the other campaigns.
    #[serde(default)]
    pub target_cpi: Option<Cents>,
    /// Most the advertiser pays for one in-app action, such as a sign-up. App campaigns are judged
    /// by it when the app events say how many actions their installs became.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_cpa_in_app: Option<Cents>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportConfig {
    pub status: ExportStatus,
    pub url_suffix: String,
    pub eu_political_ads: bool,
    pub decimal_comma: bool,
}

/// Optional `[google_ads]` values for the drive-folder Editor files.
/// Empty strings mean unset. `customer_id` is never the `000-000-0000` placeholder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GoogleAds {
    #[serde(default)]
    pub customer_id: String,
    #[serde(default)]
    pub tracking_template: String,
    #[serde(default)]
    pub devices: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub app_id: String,
}

/// Optional `[guardrails]` limits. `mads optimize` enforces them in validation, so a plan that
/// crosses one is refused. Empty values mean no limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Guardrails {
    /// The most the whole account may spend a day: the run plus the enabled campaigns outside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_account_daily: Option<Cents>,
    /// Campaigns that never get a daily budget above the one they run with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_budget_increase: Vec<String>,
    /// Campaigns whose daily budget never changes, up or down: they hold the budget they run with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lock_budget: Vec<String>,
    /// Campaigns held at a daily budget the advertiser sets (the table form of `lock_budget`),
    /// keyed by the name as written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lock_budget_at: BTreeMap<String, Cents>,
    /// A final URL a group ran with stays as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lock_final_urls: bool,
    /// With `lock_final_urls`: the pages a group may move to. Any other move is refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub final_url_allow: Vec<String>,
    /// Pages a group must end on, keyed by `Campaign / Group` or by a bare campaign name. It wins
    /// over `lock_final_urls` and `final_url_allow`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub final_url_set: BTreeMap<String, String>,
    /// Search stays on Google search: no Search Partners, no Display.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lock_networks: bool,
    /// A Search ad is rewritten only for a finding. A rewrite with no finding is left out of the
    /// files, in every group, instead of running as a test.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rewrite_only_on_findings: bool,
}

impl Guardrails {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The entry of `final_url_allow`, as written, on the same page as `url` (`page_key`).
    pub fn allowed_page(&self, url: &str) -> Option<&str> {
        let key = page_key(url)?;
        self.final_url_allow
            .iter()
            .find(|u| page_key(u).as_ref() == Some(&key))
            .map(String::as_str)
    }

    /// The page `final_url_set` forces on a group, as written. A `Campaign / Group` entry wins over
    /// a bare campaign entry. Names compare whole through `normalize`.
    pub fn forced_page(&self, campaign: &str, group: &str) -> Option<&str> {
        let norm = crate::google::normalize;
        let by = |name: &str| {
            let key = norm(name);
            self.final_url_set
                .iter()
                .find(|(k, _)| norm(k) == key)
                .map(|(_, v)| v.as_str())
        };
        by(&format!("{campaign} / {group}")).or_else(|| by(campaign))
    }

    /// True when `name` is in `no_budget_increase`, compared through `normalize`.
    pub fn blocks_increase(&self, name: &str) -> bool {
        let name = crate::google::normalize(name);
        self.no_budget_increase
            .iter()
            .any(|n| crate::google::normalize(n) == name)
    }

    /// True when `name` is in `lock_budget`, in either form, compared through `normalize`.
    pub fn locks_budget(&self, name: &str) -> bool {
        let key = crate::google::normalize(name);
        self.lock_budget
            .iter()
            .any(|n| crate::google::normalize(n) == key)
            || self.locked_at(&key).is_some()
    }

    /// The daily budget the table form of `lock_budget` sets for `name`, compared through
    /// `normalize`. None for the list form: that one holds the live budget.
    pub fn locked_value(&self, name: &str) -> Option<Cents> {
        self.locked_at(&crate::google::normalize(name))
    }

    /// `locked_value` for a key that is already normalized. `normalize` is not idempotent
    /// (NFC after lowercase can compose a mark), so each side goes through it exactly once.
    fn locked_at(&self, key: &str) -> Option<Cents> {
        self.lock_budget_at
            .iter()
            .find(|(n, _)| crate::google::normalize(n) == key)
            .map(|(_, v)| *v)
    }
}

/// Validated `business.toml`. `catalog_file` is still relative to the TOML file.
#[derive(Debug, Clone, PartialEq)]
pub struct InputFile {
    pub business: Business,
    pub budget: Budget,
    pub export: ExportConfig,
    pub catalog_file: Option<String>,
    /// Markdown notes from `mads init`, relative to the TOML file.
    pub research_file: Option<String>,
    /// Square logo for image campaigns, relative to the TOML file.
    pub logo_file: Option<String>,
    /// Campaign formats the plan must use. Empty: the plan agent picks.
    pub formats: Vec<CampaignKind>,
    /// Negatives every Search campaign carries.
    pub campaign_negatives: Vec<Keyword>,
    /// DESIGN.md, relative to the TOML file.
    pub design_file: Option<String>,
    pub focus: Option<Focus>,
    pub strategy: Option<Strategy>,
    /// The strategy text, relative to the TOML file.
    pub strategy_file: Option<String>,
    pub apps: Vec<App>,
    pub google_ads: GoogleAds,
    pub guardrails: Guardrails,
}

/// Everything `generate` consumes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub business: Business,
    pub budget: Budget,
    pub export: ExportConfig,
    pub catalog: Vec<CatalogItem>,
    /// What `mads init` learned about the business and its demand. Empty when there are no notes.
    #[serde(default)]
    pub research: String,
    /// Absolute path of a logo that passed Google's checks. Image campaigns need it.
    #[serde(default)]
    pub logo: Option<String>,
    /// Formats the account must have, at least one campaign each. Empty: the plan agent picks.
    #[serde(default)]
    pub formats: Vec<CampaignKind>,
    /// Negatives every Search campaign must carry. Absent in older `workspace.json` files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub campaign_negatives: Vec<Keyword>,
    /// Brand identity for image campaigns, from DESIGN.md. Empty without one.
    #[serde(default)]
    pub design: String,
    /// The offer the account advertises. None: the whole business.
    #[serde(default)]
    pub focus: Option<Focus>,
    /// How the account is run. None: the plan agent decides alone.
    #[serde(default)]
    pub strategy: Option<Strategy>,
    /// The apps `app_installs` campaigns promote, one per store. A `workspace.json` from before
    /// there were two stores holds a single `app`.
    #[serde(default, alias = "app", deserialize_with = "apps_or_one")]
    pub apps: Vec<App>,
    /// Account details for `--layout drive-folders`. Absent in older `workspace.json` files.
    #[serde(default)]
    pub google_ads: GoogleAds,
    /// Limits `mads optimize` enforces. Absent in older `workspace.json` files.
    #[serde(default, skip_serializing_if = "Guardrails::is_empty")]
    pub guardrails: Guardrails,
}

pub(super) fn check_len(key: &str, s: &str, min: usize, max: usize) -> Result<(), InputError> {
    let n = s.trim().chars().count();
    if (min..=max).contains(&n) {
        Ok(())
    } else {
        Err(invalid(
            key,
            format!("must be {min} to {max} chars, got {n}"),
        ))
    }
}

fn check_list(key: &str, items: &[String]) -> Result<(), InputError> {
    for (i, s) in items.iter().enumerate() {
        check_len(&format!("{key}[{i}]"), s, 1, 80)?;
    }
    Ok(())
}

/// The most places one account targets. Past this the offer is a region: name the region.
pub const MAX_LOCATIONS: usize = 10;

fn check_locations(places: &[String]) -> Result<(), InputError> {
    if places.is_empty() || places.len() > MAX_LOCATIONS {
        return Err(invalid(
            "business.locations",
            format!("must have 1 to {MAX_LOCATIONS} locations"),
        ));
    }
    let mut seen: Vec<String> = Vec::new();
    for (i, place) in places.iter().enumerate() {
        let key = format!("business.locations[{i}]");
        check_len(&key, place, 1, 80)?;
        if place.contains(';') {
            return Err(invalid(&key, "must not contain `;`"));
        }
        let folded = place.trim().to_lowercase();
        if seen.contains(&folded) {
            return Err(invalid(&key, "repeats another location"));
        }
        seen.push(folded);
    }
    Ok(())
}

fn valid_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary_ok = parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic()));
    primary_ok
        && parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

pub fn parse_input_toml(text: &str) -> Result<InputFile, InputError> {
    let raw: RawFile = toml::from_str(text).map_err(|e| InputError::Parse(e.to_string()))?;
    let b = raw.business;

    check_len("business.name", &b.name, 1, 80)?;
    if normalize_url(&b.url).is_none() {
        return Err(invalid("business.url", "must be an absolute http(s) URL"));
    }
    if !valid_language_tag(&b.language) {
        return Err(invalid(
            "business.language",
            "must be a BCP 47 tag such as pt-BR",
        ));
    }
    check_locations(&b.locations)?;
    check_len("business.goal", &b.goal, 1, 200)?;
    check_len("business.description", &b.description, 20, 4000)?;
    check_list("business.competitors", &b.competitors)?;
    check_list("business.avoid", &b.avoid)?;
    check_terms(
        "business.third_party_terms",
        &b.third_party_terms,
        MAX_TERMS,
    )?;
    let brand_terms = match b.brand_terms {
        Some(t) => {
            check_list("business.brand_terms", &t)?;
            t
        }
        None => vec![b.name.trim().to_lowercase()],
    };
    if b.pages.len() > 20 {
        return Err(invalid("business.pages", "at most 20 pages"));
    }
    let mut pages = Vec::new();
    for (i, p) in b.pages.into_iter().enumerate() {
        check_len(&format!("business.pages[{i}].name"), &p.name, 1, 80)?;
        if normalize_url(&p.url).is_none() {
            return Err(invalid(
                &format!("business.pages[{i}].url"),
                "must be an absolute http(s) URL",
            ));
        }
        pages.push(Page {
            name: p.name,
            url: p.url,
        });
    }

    let daily = Cents::from_f64(raw.budget.daily).ok_or_else(|| {
        invalid(
            "budget.daily",
            "must be greater than 0 with at most 2 decimals",
        )
    })?;
    let c = &raw.budget.currency;
    if c.len() != 3 || !c.chars().all(|ch| ch.is_ascii_uppercase()) {
        return Err(invalid("budget.currency", "must be 3 uppercase letters"));
    }
    let money = |key: &str, v: Option<f64>| {
        v.map(|v| {
            Cents::from_f64(v)
                .ok_or_else(|| invalid(key, "must be greater than 0 with at most 2 decimals"))
        })
        .transpose()
    };
    let max_cpc = money("budget.max_cpc", raw.budget.max_cpc)?;
    let target_cpa = money("budget.target_cpa", raw.budget.target_cpa)?;
    let target_cpi = money("budget.target_cpi", raw.budget.target_cpi)?;
    let target_cpa_in_app = money("budget.target_cpa_in_app", raw.budget.target_cpa_in_app)?;

    let b_tracking = b.conversion_tracking;
    let primary = b.language.split('-').next().unwrap_or("").to_lowercase();
    let comma_default = matches!(primary.as_str(), "pt" | "es" | "fr" | "de" | "it");
    let e = raw.export;
    let export = ExportConfig {
        status: e.status.unwrap_or(ExportStatus::Paused),
        url_suffix: e
            .url_suffix
            .unwrap_or_else(|| DEFAULT_URL_SUFFIX.to_string()),
        eu_political_ads: e.eu_political_ads.unwrap_or(false),
        decimal_comma: e.decimal_comma.unwrap_or(comma_default),
    };

    let business = Business {
        name: b.name,
        url: b.url,
        language: b.language,
        locations: b.locations,
        goal: b.goal,
        description: b.description,
        conversion_tracking: b.conversion_tracking,
        brand_terms,
        competitors: b.competitors,
        avoid: b.avoid,
        third_party_terms: b.third_party_terms,
        pages,
        restricted: b.restricted,
    };
    let focus = check_focus(raw.focus)?;
    let (strategy, strategy_file) = check_strategy(raw.strategy, &business, focus.as_ref())?;

    Ok(InputFile {
        business,
        budget: Budget {
            daily,
            currency: raw.budget.currency,
            max_cpc,
            target_cpa,
            target_cpi,
            target_cpa_in_app,
        },
        export,
        catalog_file: raw.catalog.map(|c| c.file),
        research_file: raw.research.map(|r| r.file),
        logo_file: raw.brand.as_ref().map(|b| b.logo.clone()),
        formats: check_formats(raw.campaigns.as_ref(), raw.brand.is_some(), b_tracking)?,
        campaign_negatives: check_campaign_negatives(raw.campaigns)?,
        design_file: raw.design.map(|d| d.file),
        focus,
        strategy,
        strategy_file,
        apps: check_apps(raw.app)?,
        google_ads: check_google_ads(raw.google_ads)?,
        guardrails: check_guardrails(raw.guardrails, daily)?,
    })
}

/// Reads only the `[guardrails]` table of a TOML file and ignores the rest. `daily` is the
/// plan's budget: the cap cannot sit below it. A file with no `[guardrails]` table is an error
/// (a typo such as `[guardrail]` would otherwise wipe the limits of the base run); an empty table
/// is valid and means no limits.
pub fn parse_guardrails_toml(text: &str, daily: Cents) -> Result<Guardrails, InputError> {
    #[derive(Deserialize)]
    struct Only {
        guardrails: Option<RawGuardrails>,
    }
    let only: Only = toml::from_str(text).map_err(|e| InputError::Parse(e.to_string()))?;
    let raw = only
        .guardrails
        .ok_or_else(|| InputError::Parse("no [guardrails] table".into()))?;
    check_guardrails(raw, daily)
}

fn check_guardrails(raw: RawGuardrails, daily: Cents) -> Result<Guardrails, InputError> {
    let max_account_daily = raw
        .max_account_daily
        .map(|v| {
            let key = "guardrails.max_account_daily";
            let cap = Cents::from_f64(v)
                .ok_or_else(|| invalid(key, "must be greater than 0 with at most 2 decimals"))?;
            if cap < daily {
                let msg = format!(
                    "must be at least budget.daily ({})",
                    daily.format_budget(false)
                );
                return Err(invalid(key, msg));
            }
            Ok(cap)
        })
        .transpose()?;
    check_campaign_names("guardrails.no_budget_increase", &raw.no_budget_increase)?;
    let (lock_budget, lock_budget_at) = match raw.lock_budget {
        RawLockBudget::Names(names) => {
            check_campaign_names("guardrails.lock_budget", &names)?;
            (names, BTreeMap::new())
        }
        RawLockBudget::Values(values) => (Vec::new(), check_locked_values(values)?),
    };
    let final_url_allow = check_final_url_allow(raw.final_url_allow)?;
    let final_url_set = check_final_url_set(raw.final_url_set)?;
    Ok(Guardrails {
        max_account_daily,
        no_budget_increase: raw.no_budget_increase,
        lock_budget,
        lock_budget_at,
        lock_final_urls: raw.lock_final_urls,
        final_url_allow,
        final_url_set,
        lock_networks: raw.lock_networks,
        rewrite_only_on_findings: raw.rewrite_only_on_findings,
    })
}

/// The most pages `guardrails.final_url_allow` lists.
pub const MAX_FINAL_URL_ALLOW: usize = 20;

/// `final_url_allow`: http or https URLs, none repeated once `page_key` folds them. Entries come
/// back trimmed.
fn check_final_url_allow(urls: Vec<String>) -> Result<Vec<String>, InputError> {
    let key = "guardrails.final_url_allow";
    if urls.len() > MAX_FINAL_URL_ALLOW {
        let msg = format!("must have at most {MAX_FINAL_URL_ALLOW} pages");
        return Err(invalid(key, msg));
    }
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (i, url) in urls.iter().enumerate() {
        let at = format!("{key}[{i}]");
        check_len(&at, url, 1, 2048)?;
        let url = url.trim();
        let page = page_key(url).ok_or_else(|| invalid(&at, "must be an http or https URL"))?;
        if seen.contains(&page) {
            return Err(invalid(&at, "repeats another page"));
        }
        seen.push(page);
        out.push(url.to_string());
    }
    Ok(out)
}

/// `final_url_set`: each name is `Campaign / Group` or a campaign, none repeated once folded by
/// `normalize`, each value an http or https URL. Names and URLs come back trimmed.
fn check_final_url_set(
    set: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, InputError> {
    let mut seen = Vec::new();
    let mut out = BTreeMap::new();
    for (name, url) in set {
        let key = format!("guardrails.final_url_set.{name}");
        check_len(&key, &name, 1, 160)?;
        let name = name.trim();
        if name.is_empty() || name.starts_with('/') || name.ends_with('/') {
            return Err(invalid(&key, "must name a campaign or 'Campaign / Group'"));
        }
        check_len(&key, &url, 1, 2048)?;
        let url = url.trim();
        page_key(url).ok_or_else(|| invalid(&key, "must be an http or https URL"))?;
        let folded = crate::google::normalize(name);
        if seen.contains(&folded) {
            return Err(invalid(&key, "repeats another name"));
        }
        seen.push(folded);
        out.insert(name.to_string(), url.to_string());
    }
    Ok(out)
}

/// The table form of `lock_budget`: each name like a list entry, each value a money key, no name
/// repeated once folded by `normalize`.
fn check_locked_values(
    values: BTreeMap<String, f64>,
) -> Result<BTreeMap<String, Cents>, InputError> {
    let mut seen = Vec::new();
    let mut out = BTreeMap::new();
    for (name, v) in values {
        let key = format!("guardrails.lock_budget.{name}");
        check_len(&key, &name, 1, 80)?;
        let cents = Cents::from_f64(v)
            .ok_or_else(|| invalid(&key, "must be greater than 0 with at most 2 decimals"))?;
        let folded = crate::google::normalize(&name);
        if seen.contains(&folded) {
            return Err(invalid(&key, "repeats another campaign"));
        }
        seen.push(folded);
        out.insert(name, cents);
    }
    Ok(out)
}

/// A list of campaign names: none empty or too long, none repeated once folded by `normalize`.
fn check_campaign_names(key: &str, names: &[String]) -> Result<(), InputError> {
    check_list(key, names)?;
    let mut seen = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let folded = crate::google::normalize(name);
        if seen.contains(&folded) {
            return Err(invalid(&format!("{key}[{i}]"), "repeats another campaign"));
        }
        seen.push(folded);
    }
    Ok(())
}

fn check_google_ads(raw: RawGoogleAds) -> Result<GoogleAds, InputError> {
    let customer_id = raw.customer_id.trim().to_string();
    if !customer_id.is_empty() {
        check_customer_id(&customer_id)?;
    }
    let tracking_template = raw.tracking_template.trim().to_string();
    if !tracking_template.is_empty() {
        check_len("google_ads.tracking_template", &tracking_template, 1, 2048)?;
    }
    let devices = raw.devices.trim().to_string();
    if !devices.is_empty() {
        check_len("google_ads.devices", &devices, 1, 80)?;
    }
    check_list("google_ads.labels", &raw.labels)?;
    let labels: Vec<String> = raw.labels.iter().map(|l| l.trim().to_string()).collect();
    if let Some(i) = labels.iter().position(|l| l.contains(';')) {
        return Err(invalid(
            &format!("google_ads.labels[{i}]"),
            "Editor separates labels with ';', so one label cannot hold it",
        ));
    }
    let app_id = raw.app_id.trim().to_string();
    if !app_id.is_empty() {
        check_drive_app_id(&app_id)?;
    }
    Ok(GoogleAds {
        customer_id,
        tracking_template,
        devices,
        labels,
        app_id,
    })
}

/// 10 digits, or `123-456-7890`. All zeros is the placeholder Vaz's sheet used.
fn check_customer_id(id: &str) -> Result<(), InputError> {
    let key = "google_ads.customer_id";
    let dashed = id.len() == 12
        && id.chars().enumerate().all(|(i, c)| match i {
            3 | 7 => c == '-',
            _ => c.is_ascii_digit(),
        });
    let plain = id.len() == 10 && id.chars().all(|c| c.is_ascii_digit());
    if !(dashed || plain) {
        return Err(invalid(key, "use 10 digits or 123-456-7890"));
    }
    if id.chars().all(|c| c == '0' || c == '-') {
        return Err(invalid(
            key,
            "000-000-0000 is a placeholder: leave customer_id empty or set the real account id",
        ));
    }
    Ok(())
}

fn check_drive_app_id(id: &str) -> Result<(), InputError> {
    let play = id.contains('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    let apple = id.chars().all(|c| c.is_ascii_digit());
    if play || apple {
        Ok(())
    } else {
        Err(invalid(
            "google_ads.app_id",
            "Google Play takes a package name such as com.example.app, the App Store a numeric id",
        ))
    }
}

/// `[campaigns] formats`: known, distinct, and possible with this file.
fn check_formats(
    raw: Option<&RawCampaigns>,
    has_logo: bool,
    conversion_tracking: bool,
) -> Result<Vec<CampaignKind>, InputError> {
    let Some(formats) = raw.and_then(|r| r.formats.as_ref()) else {
        return Ok(Vec::new());
    };
    let key = "campaigns.formats";
    if formats.is_empty() {
        return Err(invalid(
            key,
            "list at least one format, or remove [campaigns]",
        ));
    }
    let mut seen = Vec::new();
    for &f in formats {
        if seen.contains(&f) {
            return Err(invalid(key, format!("{} is listed twice", f.label())));
        }
        if f.has_images() && !has_logo {
            return Err(invalid(key, format!("{} needs [brand] logo", f.label())));
        }
        if f == CampaignKind::PerformanceMax && !conversion_tracking {
            return Err(invalid(
                key,
                "Performance Max needs business.conversion_tracking = true",
            ));
        }
        seen.push(f);
    }
    Ok(seen)
}

/// The most entries a term list (`business.third_party_terms`) holds.
const MAX_TERMS: usize = 50;
/// The most `[campaigns] negatives` entries. Google allows 100 campaign negatives, the rest is
/// room for the ones the campaign agent adds.
pub const MAX_CAMPAIGN_NEGATIVES: usize = 50;

/// A list of terms: each 1 to 80 chars, at most `max` of them, none repeated once normalized.
fn check_terms(key: &str, items: &[String], max: usize) -> Result<(), InputError> {
    if items.len() > max {
        return Err(invalid(key, format!("must have at most {max} entries")));
    }
    check_list(key, items)?;
    let mut seen = Vec::new();
    for (i, s) in items.iter().enumerate() {
        let folded = normalize(s);
        if seen.contains(&folded) {
            return Err(invalid(&format!("{key}[{i}]"), "repeats another entry"));
        }
        seen.push(folded);
    }
    Ok(())
}

/// `[campaigns] negatives`: keyword shaped, none repeated once normalized, whatever the match.
/// Texts come back trimmed.
fn check_campaign_negatives(raw: Option<RawCampaigns>) -> Result<Vec<Keyword>, InputError> {
    let key = "campaigns.negatives";
    let items = raw.map(|r| r.negatives).unwrap_or_default();
    if items.len() > MAX_CAMPAIGN_NEGATIVES {
        let msg = format!("must have at most {MAX_CAMPAIGN_NEGATIVES} entries");
        return Err(invalid(key, msg));
    }
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (i, n) in items.into_iter().enumerate() {
        let at = format!("{key}[{i}]");
        check_len(&at, &n.text, 1, 80)?;
        let text = n.text.trim();
        if text.split_whitespace().count() > KEYWORD_WORDS {
            return Err(invalid(&at, format!("at most {KEYWORD_WORDS} words")));
        }
        if let Some(c) = text.chars().find(|c| KEYWORD_FORBIDDEN.contains(*c)) {
            return Err(invalid(&at, format!("character '{c}' is not allowed")));
        }
        let folded = normalize(text);
        if seen.contains(&folded) {
            return Err(invalid(&at, "repeats another negative"));
        }
        seen.push(folded);
        out.push(Keyword {
            text: text.to_string(),
            match_type: n.match_type.unwrap_or(MatchType::Phrase),
        });
    }
    Ok(out)
}

/// Reads `business.toml` and, when configured, the catalog next to it.
pub fn load_input(path: &Path) -> Result<Input, InputError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| InputError::Io(format!("{}: {e}", path.display())))?;
    let file = parse_input_toml(&text)?;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let catalog = match &file.catalog_file {
        Some(rel) => {
            let p = dir.join(rel);
            let bytes =
                std::fs::read(&p).map_err(|e| InputError::Io(format!("{}: {e}", p.display())))?;
            parse_catalog(&bytes)?
        }
        None => Vec::new(),
    };
    let research = match &file.research_file {
        Some(rel) => load_research(&dir.join(rel))?,
        None => String::new(),
    };
    let design = match &file.design_file {
        Some(rel) => load_text(&dir.join(rel), "design.file", DESIGN_MAX_CHARS)?,
        None => String::new(),
    };
    let strategy = load_strategy(&file, &catalog, dir)?;
    let logo = match &file.logo_file {
        Some(rel) => Some(load_logo(&dir.join(rel))?),
        None => None,
    };
    Ok(Input {
        business: file.business,
        budget: file.budget,
        export: file.export,
        catalog,
        research,
        logo,
        formats: file.formats,
        campaign_negatives: file.campaign_negatives,
        design,
        focus: file.focus,
        strategy,
        apps: file.apps,
        google_ads: file.google_ads,
        guardrails: file.guardrails,
    })
}

fn check_products_in_catalog(s: &Strategy, catalog: &[CatalogItem]) -> Result<(), InputError> {
    let missing = s.products.iter().find(|p| {
        !catalog
            .iter()
            .any(|c| product_key(&c.url) == product_key(p))
    });
    match missing {
        Some(url) => Err(invalid(
            "strategy.products",
            format!("no catalog item has this page: {url}"),
        )),
        None => Ok(()),
    }
}

/// The strategy with its text, once every product is a page of the catalog.
fn load_strategy(
    file: &InputFile,
    catalog: &[CatalogItem],
    dir: &Path,
) -> Result<Option<Strategy>, InputError> {
    let Some(mut s) = file.strategy.clone() else {
        return Ok(None);
    };
    if let Some(rel) = &file.strategy_file {
        let text = load_text(&dir.join(rel), "strategy.file", STRATEGY_MAX_CHARS)?;
        s.prose = text.trim().to_string();
    }
    check_products_in_catalog(&s, catalog)?;
    Ok(Some(s))
}

/// Checks the logo against Google's limits and returns its absolute path.
fn load_logo(path: &Path) -> Result<String, InputError> {
    let bytes =
        std::fs::read(path).map_err(|e| InputError::Io(format!("{}: {e}", path.display())))?;
    crate::images::check_logo(&bytes)
        .map_err(|e| invalid("brand.logo", format!("{}: {e}", path.display())))?;
    let abs = std::path::absolute(path)
        .map_err(|e| InputError::Io(format!("{}: {e}", path.display())))?;
    Ok(abs.display().to_string())
}

fn load_research(path: &Path) -> Result<String, InputError> {
    load_text(path, "research.file", RESEARCH_MAX_CHARS)
}

/// A Markdown file that goes into prompts, so it has a size limit.
fn load_text(path: &Path, key: &str, max: usize) -> Result<String, InputError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| InputError::Io(format!("{}: {e}", path.display())))?;
    let n = text.chars().count();
    if n > max {
        return Err(invalid(
            key,
            format!("{} has {n} chars, at most {max}", path.display()),
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
[business]
name = "Vinellu"
url = "https://vinellu.com"
language = "pt-BR"
locations = ["Brazil"]
goal = "cadastros no app"
description = "App social de vinhos com reviews, safras e harmonização."

[budget]
daily = 50
currency = "BRL"
"#;

    fn with(replace_from: &str, replace_to: &str) -> String {
        MINIMAL.replace(replace_from, replace_to)
    }

    fn err_key(toml: &str) -> String {
        match parse_input_toml(toml) {
            Err(InputError::Invalid { key, .. }) => key,
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn minimal_applies_defaults() {
        let f = parse_input_toml(MINIMAL).unwrap();
        assert_eq!(f.business.brand_terms, vec!["vinellu"]);
        assert_eq!(f.budget.daily, Cents(5000));
        assert_eq!(f.export.status, ExportStatus::Paused);
        assert!(f.export.decimal_comma);
        assert!(!f.export.eu_political_ads);
        assert!(f.export.url_suffix.contains("{mads_campaign}"));
        assert!(!f.business.conversion_tracking);
        assert_eq!(f.catalog_file, None);
    }

    #[test]
    fn decimal_comma_defaults_by_language() {
        let f = parse_input_toml(&with("pt-BR", "en-US")).unwrap();
        assert!(!f.export.decimal_comma);
        let f = parse_input_toml(&with("pt-BR", "es-AR")).unwrap();
        assert!(f.export.decimal_comma);
    }

    #[test]
    fn explicit_decimal_comma_wins() {
        let toml = format!("{MINIMAL}\n[export]\ndecimal_comma = false\n");
        assert!(!parse_input_toml(&toml).unwrap().export.decimal_comma);
    }

    #[test]
    fn unknown_key_is_rejected() {
        let toml = with("goal =", "gooal = \"x\"\ngoal =");
        assert!(matches!(parse_input_toml(&toml), Err(InputError::Parse(_))));
    }

    #[test]
    fn several_locations_are_kept_in_order() {
        let toml = with(
            "[\"Brazil\"]",
            "[\"Belo Horizonte,State of Minas Gerais,Brazil\", \"Sao Paulo,State of Sao Paulo,Brazil\"]",
        );
        let b = parse_input_toml(&toml).unwrap().business;
        assert_eq!(b.locations.len(), 2);
        assert_eq!(
            b.locations_cell(),
            "Belo Horizonte,State of Minas Gerais,Brazil;Sao Paulo,State of Sao Paulo,Brazil"
        );
    }

    #[test]
    fn bad_location_lists_are_rejected() {
        let eleven: Vec<String> = (0..11).map(|i| format!("\"City {i}\"")).collect();
        let cases = [
            ("[]", "business.locations"),
            (
                &format!("[{}]", eleven.join(", "))[..],
                "business.locations",
            ),
            ("[\"Brazil\", \" brazil \"]", "business.locations[1]"),
            ("[\"Brazil\", \"\"]", "business.locations[1]"),
            ("[\"Brazil;Chile\"]", "business.locations[0]"),
        ];
        for (list, key) in cases {
            assert_eq!(err_key(&with("[\"Brazil\"]", list)), key, "{list}");
        }
    }

    #[test]
    fn empty_name_rejected() {
        assert_eq!(err_key(&with("\"Vinellu\"", "\"  \"")), "business.name");
    }

    #[test]
    fn relative_url_rejected() {
        assert_eq!(
            err_key(&with("https://vinellu.com", "vinellu.com")),
            "business.url"
        );
    }

    #[test]
    fn short_description_rejected() {
        let toml = with(
            "App social de vinhos com reviews, safras e harmonização.",
            "curto",
        );
        assert_eq!(err_key(&toml), "business.description");
    }

    #[test]
    fn budget_with_three_decimals_rejected() {
        assert_eq!(
            err_key(&with("daily = 50", "daily = 50.123")),
            "budget.daily"
        );
    }

    #[test]
    fn zero_budget_rejected() {
        assert_eq!(err_key(&with("daily = 50", "daily = 0")), "budget.daily");
    }

    #[test]
    fn lowercase_currency_rejected() {
        assert_eq!(err_key(&with("BRL", "brl")), "budget.currency");
    }

    #[test]
    fn bad_language_tag_rejected() {
        assert_eq!(
            err_key(&with("pt-BR", "portugues do brasil")),
            "business.language"
        );
    }

    #[test]
    fn page_url_must_be_absolute() {
        let toml = MINIMAL.replace(
            "[budget]",
            "[[business.pages]]\nname = \"App\"\nurl = \"/app\"\n\n[budget]",
        );
        assert_eq!(err_key(&toml), "business.pages[0].url");
    }

    #[test]
    fn targets_are_optional_and_checked_like_the_budget() {
        let f = parse_input_toml(MINIMAL).unwrap();
        assert_eq!((f.budget.target_cpa, f.budget.target_cpi), (None, None));
        let toml = with(
            "currency = \"BRL\"",
            "currency = \"BRL\"\ntarget_cpa = 40.0\ntarget_cpi = 2.5",
        );
        let f = parse_input_toml(&toml).unwrap();
        assert_eq!(f.budget.target_cpa, Some(Cents(4000)));
        assert_eq!(f.budget.target_cpi, Some(Cents(250)));
        for key in ["target_cpa", "target_cpi"] {
            let bad = with(
                "currency = \"BRL\"",
                &format!("currency = \"BRL\"\n{key} = 0"),
            );
            assert_eq!(err_key(&bad), format!("budget.{key}"));
            let bad = with(
                "currency = \"BRL\"",
                &format!("currency = \"BRL\"\n{key} = 1.234"),
            );
            assert_eq!(err_key(&bad), format!("budget.{key}"));
        }
    }

    #[test]
    fn max_cpc_must_have_two_decimals_at_most() {
        let toml = MINIMAL.replace("currency = \"BRL\"", "currency = \"BRL\"\nmax_cpc = 1.234");
        assert_eq!(err_key(&toml), "budget.max_cpc");
    }

    #[test]
    fn guardrails_are_optional_and_parse_all_keys() {
        assert!(parse_input_toml(MINIMAL).unwrap().guardrails.is_empty());
        let toml = format!(
            "{MINIMAL}\n[guardrails]\nmax_account_daily = 120.5\nno_budget_increase = [\"Acme - Brand\"]\nlock_budget = [\"Acme - Search\"]\nlock_final_urls = true\nlock_networks = true\nrewrite_only_on_findings = true\n"
        );
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert_eq!(g.max_account_daily, Some(Cents(12050)));
        assert_eq!(g.no_budget_increase, vec!["Acme - Brand"]);
        assert_eq!(g.lock_budget, vec!["Acme - Search"]);
        assert!(g.lock_final_urls && g.lock_networks && g.rewrite_only_on_findings);
        assert!(g.blocks_increase("  acme -  BRAND "));
        assert!(!g.blocks_increase("Acme - Search"));
        assert!(g.locks_budget("  acme -  SEARCH "));
        assert!(!g.locks_budget("Acme - Brand"));
    }

    #[test]
    fn guardrails_reject_empty_and_repeated_locked_names() {
        let twice = format!("{MINIMAL}\n[guardrails]\nlock_budget = [\"Brand\", \" brand \"]\n");
        assert_eq!(err_key(&twice), "guardrails.lock_budget[1]");
        let blank = format!("{MINIMAL}\n[guardrails]\nlock_budget = [\"  \"]\n");
        assert_eq!(err_key(&blank), "guardrails.lock_budget[0]");
        let empty = format!("{MINIMAL}\n[guardrails]\nno_budget_increase = [\"\"]\n");
        assert_eq!(err_key(&empty), "guardrails.no_budget_increase[0]");
        let both = format!(
            "{MINIMAL}\n[guardrails]\nno_budget_increase = [\"Brand\"]\nlock_budget = [\"Brand\"]\n"
        );
        let g = parse_input_toml(&both).unwrap().guardrails;
        assert!(g.blocks_increase("Brand") && g.locks_budget("Brand"));
    }

    fn lock_table(body: &str) -> String {
        format!("{MINIMAL}\n[guardrails]\nlock_budget = {{ {body} }}\n")
    }

    #[test]
    fn lock_budget_takes_a_table_of_name_to_daily_budget() {
        let g = parse_input_toml(&lock_table("\"Acme - Search\" = 616.49"))
            .unwrap()
            .guardrails;
        assert!(g.lock_budget.is_empty());
        assert_eq!(g.lock_budget_at["Acme - Search"], Cents(61649));
        assert!(g.locks_budget("  acme -  SEARCH "));
        assert_eq!(g.locked_value(" ACME - search "), Some(Cents(61649)));
        assert!(!g.locks_budget("Acme - Brand"));
        assert_eq!(g.locked_value("Acme - Brand"), None);
        let whole = parse_input_toml(&lock_table("\"Brand\" = 20"))
            .unwrap()
            .guardrails;
        assert_eq!(whole.locked_value("Brand"), Some(Cents(2000)));
    }

    // J + combining caron has no precomposed capital, so a second `normalize` pass would
    // compose it to U+01F0 and miss the key that was normalized once.
    #[test]
    fn a_lock_on_a_name_with_a_combining_mark_holds_in_both_forms() {
        let name = "Brand J\u{030c} - Search";
        let list = format!("{MINIMAL}\n[guardrails]\nlock_budget = [\"{name}\"]\n");
        let g = parse_input_toml(&list).unwrap().guardrails;
        assert!(g.locks_budget(name));
        assert!(g.locks_budget("  BRAND J\u{030c} -  search "));
        assert_eq!(g.locked_value(name), None);
        let table = lock_table(&format!("\"{name}\" = 100"));
        let g = parse_input_toml(&table).unwrap().guardrails;
        assert!(g.locks_budget(name));
        assert!(g.locks_budget("  BRAND J\u{030c} -  search "));
        assert_eq!(g.locked_value(name), Some(Cents(10000)));
    }

    #[test]
    fn the_list_form_has_no_explicit_value() {
        let toml = format!("{MINIMAL}\n[guardrails]\nlock_budget = [\"Acme - Search\"]\n");
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert!(g.locks_budget("Acme - Search"));
        assert_eq!(g.locked_value("Acme - Search"), None);
        assert!(g.lock_budget_at.is_empty());
        let json = serde_json::to_value(&g).unwrap();
        assert_eq!(json, serde_json::json!({"lock_budget": ["Acme - Search"]}));
    }

    #[test]
    fn the_table_form_survives_workspace_json() {
        let g = parse_input_toml(&lock_table("\"Brand\" = 15.5"))
            .unwrap()
            .guardrails;
        let json = serde_json::to_string(&g).unwrap();
        let back: Guardrails = serde_json::from_str(&json).unwrap();
        assert_eq!(back, g);
    }

    #[test]
    fn lock_budget_values_are_money_keys() {
        for bad in ["0", "-5", "1.234"] {
            let toml = lock_table(&format!("\"Acme - Search\" = {bad}"));
            assert_eq!(
                err_key(&toml),
                "guardrails.lock_budget.Acme - Search",
                "value {bad}"
            );
        }
    }

    #[test]
    fn lock_budget_table_names_are_checked_like_the_list() {
        let blank = lock_table("\"\" = 10");
        assert_eq!(err_key(&blank), "guardrails.lock_budget.");
        let long = lock_table(&format!("\"{}\" = 10", "x".repeat(81)));
        assert!(err_key(&long).starts_with("guardrails.lock_budget."));
        let twice = lock_table("\"Brand\" = 10, \" brand \" = 12");
        match parse_input_toml(&twice) {
            Err(InputError::Invalid { key, message }) => {
                assert!(key.starts_with("guardrails.lock_budget."), "{key}");
                assert_eq!(message, "repeats another campaign");
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
        let same = lock_table("\"Brand\" = 10, \"Brand\" = 12");
        assert!(matches!(parse_input_toml(&same), Err(InputError::Parse(_))));
    }

    #[test]
    fn a_table_name_in_no_budget_increase_is_blocked_and_locked() {
        let toml = format!(
            "{MINIMAL}\n[guardrails]\nno_budget_increase = [\"Brand\"]\nlock_budget = {{ \"Brand\" = 25 }}\n"
        );
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert!(g.blocks_increase("Brand") && g.locks_budget("Brand"));
    }

    #[test]
    fn parse_guardrails_toml_reads_the_table_form() {
        let text = "[guardrails]\nlock_budget = { \"Brand\" = 18.5 }\n";
        let g = parse_guardrails_toml(text, Cents(5000)).unwrap();
        assert_eq!(g.locked_value("brand"), Some(Cents(1850)));
        let bad = "[guardrails]\nlock_budget = { \"Brand\" = 0 }\n";
        match parse_guardrails_toml(bad, Cents(5000)) {
            Err(InputError::Invalid { key, .. }) => assert_eq!(key, "guardrails.lock_budget.Brand"),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn final_url_allow_parses_and_finds_a_page_by_its_key() {
        let toml = format!(
            "{MINIMAL}\n[guardrails]\nlock_final_urls = true\nfinal_url_allow = [\"https://example.com/app\", \" https://example.com/pricing/ \"]\n"
        );
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert_eq!(
            g.final_url_allow,
            vec!["https://example.com/app", "https://example.com/pricing/"]
        );
        assert_eq!(
            g.allowed_page("https://EXAMPLE.com/app/"),
            Some("https://example.com/app")
        );
        assert_eq!(
            g.allowed_page("https://example.com/pricing"),
            Some("https://example.com/pricing/")
        );
        assert_eq!(g.allowed_page("https://example.com/plans"), None);
        assert_eq!(g.allowed_page("not a url"), None);
    }

    #[test]
    fn final_url_allow_rejects_an_empty_entry_a_non_url_and_a_repeat() {
        let key = |list: &str| {
            err_key(&format!(
                "{MINIMAL}\n[guardrails]\nlock_final_urls = true\nfinal_url_allow = {list}\n"
            ))
        };
        assert_eq!(key("[\"\"]"), "guardrails.final_url_allow[0]");
        assert_eq!(key("[\"  \"]"), "guardrails.final_url_allow[0]");
        assert_eq!(
            key("[\"https://example.com/a\", \"example.com/app\"]"),
            "guardrails.final_url_allow[1]"
        );
        assert_eq!(
            key("[\"ftp://example.com/app\"]"),
            "guardrails.final_url_allow[0]"
        );
        assert_eq!(
            key("[\"https://example.com/app\", \"https://EXAMPLE.com/app/\"]"),
            "guardrails.final_url_allow[1]"
        );
        let long = format!("[\"https://example.com/{}\"]", "a".repeat(2048));
        assert_eq!(key(&long), "guardrails.final_url_allow[0]");
    }

    #[test]
    fn final_url_allow_holds_at_most_twenty_pages() {
        let list = |n: usize| {
            let urls: Vec<String> = (0..n)
                .map(|i| format!("\"https://example.com/{i}\""))
                .collect();
            format!(
                "{MINIMAL}\n[guardrails]\nlock_final_urls = true\nfinal_url_allow = [{}]\n",
                urls.join(", ")
            )
        };
        assert!(parse_input_toml(&list(20)).is_ok());
        assert_eq!(err_key(&list(21)), "guardrails.final_url_allow");
    }

    #[test]
    fn final_url_allow_without_the_lock_parses() {
        let toml =
            format!("{MINIMAL}\n[guardrails]\nfinal_url_allow = [\"https://example.com/app\"]\n");
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert!(!g.lock_final_urls);
        assert_eq!(g.final_url_allow, vec!["https://example.com/app"]);
        assert!(!g.is_empty());
    }

    #[test]
    fn parse_guardrails_toml_reads_final_url_allow() {
        let text = "[guardrails]\nlock_final_urls = true\nfinal_url_allow = [\"https://example.com/app\"]\n";
        let g = parse_guardrails_toml(text, Cents(5000)).unwrap();
        assert_eq!(g.final_url_allow, vec!["https://example.com/app"]);
        let bad = "[guardrails]\nfinal_url_allow = [\"\"]\n";
        assert!(matches!(
            parse_guardrails_toml(bad, Cents(5000)),
            Err(InputError::Invalid { .. })
        ));
    }

    #[test]
    fn final_url_set_parses_trims_and_picks_the_group_entry_first() {
        let toml = format!(
            "{MINIMAL}\n[guardrails.final_url_set]\n\"Acme / Feed\" = \" https://example.com/app \"\n\"Acme\" = \"https://example.com/home\"\n"
        );
        let g = parse_input_toml(&toml).unwrap().guardrails;
        assert_eq!(g.final_url_set.len(), 2);
        assert_eq!(
            g.forced_page("acme", "FEED"),
            Some("https://example.com/app")
        );
        assert_eq!(
            g.forced_page("Acme", "Other"),
            Some("https://example.com/home")
        );
        assert_eq!(g.forced_page("Beta", "Feed"), None);
        assert!(!g.is_empty());
    }

    #[test]
    fn final_url_set_absent_is_empty_and_a_group_alone_does_not_match_a_campaign() {
        let g = parse_input_toml(&format!(
            "{MINIMAL}\n[guardrails]\nlock_final_urls = true\n"
        ))
        .unwrap()
        .guardrails;
        assert!(g.final_url_set.is_empty());
        assert_eq!(g.forced_page("Acme", "Feed"), None);
    }

    #[test]
    fn final_url_set_rejects_an_empty_name_a_bad_url_and_a_repeat() {
        let key = |body: &str| err_key(&format!("{MINIMAL}\n[guardrails.final_url_set]\n{body}\n"));
        assert_eq!(
            key("\"\" = \"https://example.com/a\""),
            "guardrails.final_url_set."
        );
        assert_eq!(
            key("\"  \" = \"https://example.com/a\""),
            "guardrails.final_url_set.  "
        );
        assert_eq!(
            key("\"Acme / \" = \"https://example.com/a\""),
            "guardrails.final_url_set.Acme / "
        );
        assert_eq!(
            key("\"Acme\" = \"ftp://example.com/a\""),
            "guardrails.final_url_set.Acme"
        );
        assert_eq!(key("\"Acme\" = \"nope\""), "guardrails.final_url_set.Acme");
        assert_eq!(key("\"Acme\" = \"\""), "guardrails.final_url_set.Acme");
        assert_eq!(
            key(
                "\"Acme / Feed\" = \"https://example.com/a\"\n\"acme / feed \" = \"https://example.com/b\""
            ),
            "guardrails.final_url_set.acme / feed "
        );
    }

    #[test]
    fn parse_guardrails_toml_reads_final_url_set() {
        let text = "[guardrails.final_url_set]\n\"Acme / Feed\" = \"https://example.com/app\"\n";
        let g = parse_guardrails_toml(text, Cents(5000)).unwrap();
        assert_eq!(
            g.forced_page("Acme", "Feed"),
            Some("https://example.com/app")
        );
        let bad = "[guardrails.final_url_set]\n\"Acme\" = \"x\"\n";
        assert!(matches!(
            parse_guardrails_toml(bad, Cents(5000)),
            Err(InputError::Invalid { .. })
        ));
    }

    #[test]
    fn guardrails_reject_unknown_keys_a_low_cap_and_repeated_names() {
        let unknown = format!("{MINIMAL}\n[guardrails]\nmax_total = 10\n");
        assert!(matches!(
            parse_input_toml(&unknown),
            Err(InputError::Parse(_))
        ));
        let low = format!("{MINIMAL}\n[guardrails]\nmax_account_daily = 49.99\n");
        assert_eq!(err_key(&low), "guardrails.max_account_daily");
        let at = format!("{MINIMAL}\n[guardrails]\nmax_account_daily = 50\n");
        assert!(parse_input_toml(&at).is_ok());
        let twice =
            format!("{MINIMAL}\n[guardrails]\nno_budget_increase = [\"Acme\", \" acme \"]\n");
        assert_eq!(err_key(&twice), "guardrails.no_budget_increase[1]");
    }

    #[test]
    fn guardrails_stay_out_of_workspace_json_when_empty_and_old_files_load() {
        let f = parse_input_toml(MINIMAL).unwrap();
        let json = serde_json::to_value(&f.guardrails).unwrap();
        assert_eq!(json, serde_json::json!({}));
        let g: Guardrails = serde_json::from_str("{}").unwrap();
        assert!(g.is_empty());
        assert!(!g.rewrite_only_on_findings);
        let on = Guardrails {
            rewrite_only_on_findings: true,
            ..Guardrails::default()
        };
        assert!(!on.is_empty());
        assert_eq!(
            serde_json::to_value(&on).unwrap(),
            serde_json::json!({ "rewrite_only_on_findings": true })
        );
    }

    #[test]
    fn parse_guardrails_toml_reads_only_its_table() {
        let text = "[unrelated]\nx = 1\n[guardrails]\nlock_final_urls = true\nlock_budget = [\"Brand\"]\nmax_account_daily = 90\nrewrite_only_on_findings = true\n";
        let g = parse_guardrails_toml(text, Cents(5000)).unwrap();
        assert!(g.lock_final_urls && g.rewrite_only_on_findings);
        assert_eq!(g.lock_budget, vec!["Brand"]);
        assert_eq!(g.max_account_daily, Some(Cents(9000)));
        let low = parse_guardrails_toml("[guardrails]\nmax_account_daily = 10\n", Cents(5000));
        assert!(matches!(low, Err(InputError::Invalid { .. })));
    }

    #[test]
    fn parse_guardrails_toml_needs_the_table() {
        for text in [
            "",
            "[unrelated]\nx = 1\n",
            "[guardrail]\nmax_account_daily = 90\n",
        ] {
            let err = parse_guardrails_toml(text, Cents(5000)).unwrap_err();
            assert!(
                matches!(&err, InputError::Parse(m) if m == "no [guardrails] table"),
                "{text:?} gave {err:?}"
            );
        }
    }

    #[test]
    fn parse_guardrails_toml_takes_an_empty_table_as_no_limits() {
        let g = parse_guardrails_toml("[guardrails]\n", Cents(5000)).unwrap();
        assert!(g.is_empty());
    }

    #[test]
    fn google_ads_is_optional_and_rejects_the_placeholder_customer_id() {
        let f = parse_input_toml(MINIMAL).unwrap();
        assert!(f.google_ads.customer_id.is_empty());
        assert!(f.google_ads.app_id.is_empty());
        let toml = format!(
            "{MINIMAL}\n[google_ads]\ncustomer_id = \"123-456-7890\"\ndevices = \"Mobile;Desktop;Tablet\"\nlabels = [\"estrutural\"]\napp_id = \"com.vinellu.app\"\ntracking_template = \"{{lpurl}}?utm_campaign={{mads_campaign}}\"\n"
        );
        let f = parse_input_toml(&toml).unwrap();
        assert_eq!(f.google_ads.customer_id, "123-456-7890");
        assert_eq!(f.google_ads.labels, vec!["estrutural"]);
        assert_eq!(f.google_ads.app_id, "com.vinellu.app");
        let placeholder = format!("{MINIMAL}\n[google_ads]\ncustomer_id = \"000-000-0000\"\n");
        assert_eq!(err_key(&placeholder), "google_ads.customer_id");
        let joined = format!("{MINIMAL}\n[google_ads]\nlabels = [\"ok\", \"a;b\"]\n");
        assert_eq!(
            err_key(&joined),
            "google_ads.labels[1]",
            "Editor splits labels on ';'"
        );
        let padded = format!("{MINIMAL}\n[google_ads]\nlabels = [\"  estrutural \"]\n");
        assert_eq!(
            parse_input_toml(&padded).unwrap().google_ads.labels,
            vec!["estrutural"]
        );
    }

    #[test]
    fn customer_id_takes_ten_digits_plain_or_dashed() {
        for ok in ["1234567890", "123-456-7890"] {
            assert!(check_customer_id(ok).is_ok(), "{ok}");
        }
        for bad in [
            "123456789",
            "12345678901",
            "123-456-789a",
            "12-3456-7890",
            "1234-56-7890",
            "123-456-78900",
            "123--456-789",
            "abc-def-ghij",
            "123 456 7890",
            "0000000000",
            "000-000-0000",
            "１２３-456-7890",
        ] {
            assert!(check_customer_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn catalog_file_is_read_from_toml() {
        let toml = format!("{MINIMAL}\n[catalog]\nfile = \"catalog.csv\"\n");
        assert_eq!(
            parse_input_toml(&toml).unwrap().catalog_file.as_deref(),
            Some("catalog.csv")
        );
    }

    #[test]
    fn load_input_reads_catalog_relative_to_the_toml() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[catalog]\nfile = \"c.csv\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::write(
            dir.path().join("c.csv"),
            "name,url\nAlamos,https://vinellu.com/w/a\n",
        )
        .unwrap();
        let input = load_input(&dir.path().join("business.toml")).unwrap();
        assert_eq!(input.catalog.len(), 1);
        assert_eq!(input.catalog[0].id, "alamos");
    }

    #[test]
    fn load_input_reads_the_research_notes_relative_to_the_toml() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[research]\nfile = \"notes.md\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::write(
            dir.path().join("notes.md"),
            "# Research\n\nPeople search labels.",
        )
        .unwrap();
        let input = load_input(&dir.path().join("business.toml")).unwrap();
        assert_eq!(input.research, "# Research\n\nPeople search labels.");
    }

    #[test]
    fn without_research_the_notes_are_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("business.toml"), MINIMAL).unwrap();
        assert_eq!(
            load_input(&dir.path().join("business.toml"))
                .unwrap()
                .research,
            ""
        );
    }

    #[test]
    fn a_missing_research_file_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[research]\nfile = \"gone.md\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        assert!(matches!(
            load_input(&dir.path().join("business.toml")),
            Err(InputError::Io(_))
        ));
    }

    #[test]
    fn research_notes_over_the_limit_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[research]\nfile = \"notes.md\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::write(
            dir.path().join("notes.md"),
            "x".repeat(RESEARCH_MAX_CHARS + 1),
        )
        .unwrap();
        match load_input(&dir.path().join("business.toml")) {
            Err(InputError::Invalid { key, .. }) => assert_eq!(key, "research.file"),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn a_workspace_written_before_research_existed_still_loads() {
        let mut v = serde_json::to_value(crate::testutil::input()).unwrap();
        v.as_object_mut().unwrap().remove("research");
        let input: Input = serde_json::from_value(v).unwrap();
        assert_eq!(input.research, "");
    }

    fn logo_png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn load_input_checks_the_logo_and_stores_its_absolute_path() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[brand]\nlogo = \"brand/logo.png\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::create_dir(dir.path().join("brand")).unwrap();
        std::fs::write(dir.path().join("brand/logo.png"), logo_png(300, 300)).unwrap();
        let input = load_input(&dir.path().join("business.toml")).unwrap();
        let logo = input.logo.unwrap();
        assert!(Path::new(&logo).is_absolute());
        assert!(logo.ends_with("brand/logo.png"));
    }

    #[test]
    fn a_logo_that_is_not_square_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!("{MINIMAL}\n[brand]\nlogo = \"logo.png\"\n");
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::write(dir.path().join("logo.png"), logo_png(400, 200)).unwrap();
        match load_input(&dir.path().join("business.toml")) {
            Err(InputError::Invalid { key, message }) => {
                assert_eq!(key, "brand.logo");
                assert!(message.contains("square"), "{message}");
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn without_brand_there_is_no_logo() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("business.toml"), MINIMAL).unwrap();
        assert_eq!(
            load_input(&dir.path().join("business.toml")).unwrap().logo,
            None
        );
    }

    #[test]
    fn restricted_categories_are_optional_and_known() {
        assert!(
            parse_input_toml(MINIMAL)
                .unwrap()
                .business
                .restricted
                .is_empty()
        );
        let toml = MINIMAL.replace("goal =", "restricted = [\"alcohol\"]\ngoal =");
        assert_eq!(
            parse_input_toml(&toml).unwrap().business.restricted,
            [RestrictedCategory::Alcohol]
        );
        let unknown = MINIMAL.replace("goal =", "restricted = [\"wine\"]\ngoal =");
        assert!(matches!(
            parse_input_toml(&unknown),
            Err(InputError::Parse(_))
        ));
    }

    #[test]
    fn app_is_optional_and_checked() {
        assert!(parse_input_toml(MINIMAL).unwrap().apps.is_empty());
        let play = format!("{MINIMAL}\n[app]\nstore = \"google_play\"\nid = \"com.vinellu.app\"\n");
        let input = parse_input_toml(&play).unwrap();
        let app = input.app_for(None).unwrap();
        assert_eq!(
            app.store_url(),
            "https://play.google.com/store/apps/details?id=com.vinellu.app"
        );
        assert_eq!(app.store_label(), "Google Play");
        let apple = format!("{MINIMAL}\n[app]\nstore = \"app_store\"\nid = \"1234567\"\n");
        assert_eq!(
            parse_input_toml(&apple)
                .unwrap()
                .app_for(None)
                .unwrap()
                .store_url(),
            "https://apps.apple.com/app/id1234567"
        );
        let bad = format!("{MINIMAL}\n[app]\nstore = \"app_store\"\nid = \"com.x\"\n");
        assert_eq!(err_key(&bad), "app.id");
    }

    const PLAY_APP: &str = "\n[[app]]\nstore = \"google_play\"\nid = \"com.example.app\"\n";

    #[test]
    fn an_app_optimizes_for_installs_unless_it_says_otherwise() {
        let input = parse_input_toml(&format!("{MINIMAL}{PLAY_APP}")).unwrap();
        assert_eq!(input.apps[0].optimize_for, AppGoal::Installs);
        assert_eq!(input.apps[0].conversion_action, "");
        let explicit = format!("{PLAY_APP}optimize_for = \"installs\"\n");
        let input = parse_input_toml(&format!("{MINIMAL}{explicit}")).unwrap();
        assert_eq!(input.apps[0].optimize_for, AppGoal::Installs);
    }

    #[test]
    fn an_app_can_optimize_for_an_in_app_action() {
        let goal = "optimize_for = \"in_app_actions\"\nconversion_action = \" Sign up \"\n";
        let input = parse_input_toml(&format!("{MINIMAL}{PLAY_APP}{goal}")).unwrap();
        let app = &input.apps[0];
        assert_eq!(app.optimize_for, AppGoal::InAppActions);
        assert_eq!(app.conversion_action, "Sign up", "trimmed");
    }

    #[test]
    fn in_app_actions_need_a_conversion_action() {
        let missing = format!("{PLAY_APP}optimize_for = \"in_app_actions\"\n");
        assert_eq!(
            err_key(&format!("{MINIMAL}{missing}")),
            "app.conversion_action"
        );
        let blank = format!("{missing}conversion_action = \"  \"\n");
        assert_eq!(
            err_key(&format!("{MINIMAL}{blank}")),
            "app.conversion_action"
        );
        let orphan = format!("{PLAY_APP}conversion_action = \"Sign up\"\n");
        assert_eq!(
            err_key(&format!("{MINIMAL}{orphan}")),
            "app.conversion_action"
        );
    }

    #[test]
    fn the_app_goal_rejects_unknown_values_and_keys() {
        let bad = format!("{PLAY_APP}optimize_for = \"purchases\"\n");
        assert!(matches!(
            parse_input_toml(&format!("{MINIMAL}{bad}")),
            Err(InputError::Parse(_))
        ));
        let typo = format!("{PLAY_APP}conversion_actions = \"Sign up\"\n");
        assert!(matches!(
            parse_input_toml(&format!("{MINIMAL}{typo}")),
            Err(InputError::Parse(_))
        ));
    }

    #[test]
    fn the_in_app_goal_survives_a_workspace_round_trip_and_old_ones_load() {
        let goal = "optimize_for = \"in_app_actions\"\nconversion_action = \"Sign up\"\n";
        let f = parse_input_toml(&format!("{MINIMAL}{PLAY_APP}{goal}")).unwrap();
        let json = serde_json::to_value(&f.apps).unwrap();
        let back: Vec<App> = serde_json::from_value(json).unwrap();
        assert_eq!(back, f.apps);
        let plain = parse_input_toml(&format!("{MINIMAL}{PLAY_APP}")).unwrap();
        let json = serde_json::to_value(&plain.apps).unwrap();
        assert_eq!(
            json[0],
            serde_json::json!({"store": "google_play", "id": "com.example.app"}),
            "an installs app saves what it saved before"
        );
    }

    #[test]
    fn the_in_app_target_is_optional_and_checked_like_the_other_targets() {
        let f = parse_input_toml(MINIMAL).unwrap();
        assert_eq!(f.budget.target_cpa_in_app, None);
        let toml = with(
            "currency = \"BRL\"",
            "currency = \"BRL\"\ntarget_cpa_in_app = 12.5",
        );
        let f = parse_input_toml(&toml).unwrap();
        assert_eq!(f.budget.target_cpa_in_app, Some(Cents(1250)));
        for bad in ["0", "1.234"] {
            let toml = with(
                "currency = \"BRL\"",
                &format!("currency = \"BRL\"\ntarget_cpa_in_app = {bad}"),
            );
            assert_eq!(err_key(&toml), "budget.target_cpa_in_app");
        }
    }

    const BOTH_APPS: &str = "\n[[app]]\nstore = \"google_play\"\nid = \"com.vinellu.app\"\n\n[[app]]\nstore = \"app_store\"\nid = \"6751919708\"\n";

    #[test]
    fn an_app_per_store_is_accepted() {
        let input = parse_input_toml(&format!("{MINIMAL}{BOTH_APPS}")).unwrap();
        assert_eq!(input.apps.len(), 2);
        let play = input.app_for(Some(AppStore::GooglePlay)).unwrap();
        assert_eq!(play.id, "com.vinellu.app");
        let apple = input.app_for(Some(AppStore::AppStore)).unwrap();
        assert_eq!(apple.store_label(), "iTunes");
        assert!(
            input.app_for(None).is_none(),
            "two apps: a campaign must name its store"
        );
    }

    #[test]
    fn the_app_flag_names_the_store_and_the_id() {
        let specs = ["google_play=com.vinellu.app", "app_store=6751919708"].map(String::from);
        let apps = apps_from_specs(&specs).unwrap();
        assert_eq!(
            apps.iter()
                .map(|a| (a.store, a.id.as_str()))
                .collect::<Vec<_>>(),
            [
                (AppStore::GooglePlay, "com.vinellu.app"),
                (AppStore::AppStore, "6751919708")
            ]
        );
        let key = |spec: &[&str]| match apps_from_specs(
            &spec.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        ) {
            Err(InputError::Invalid { key, .. }) => key,
            other => panic!("expected an invalid app, got {other:?}"),
        };
        assert_eq!(key(&["com.vinellu.app"]), "app.store", "no store");
        assert_eq!(key(&["play=com.vinellu.app"]), "app.store", "unknown store");
        assert_eq!(
            key(&["app_store=com.vinellu.app"]),
            "app.id",
            "id of the wrong store"
        );
        assert_eq!(
            key(&["google_play=com.a.app", "google_play=com.b.app"]),
            "app.store"
        );
    }

    #[test]
    fn two_apps_of_one_store_are_refused() {
        let twice = "\n[[app]]\nstore = \"google_play\"\nid = \"com.a.app\"\n\n[[app]]\nstore = \"google_play\"\nid = \"com.b.app\"\n";
        assert_eq!(err_key(&format!("{MINIMAL}{twice}")), "app.store");
    }

    #[test]
    fn a_workspace_saved_with_one_app_still_loads() {
        let mut input = crate::testutil::input();
        input.apps = parse_input_toml(&format!("{MINIMAL}{BOTH_APPS}"))
            .unwrap()
            .apps;
        let mut json = serde_json::to_value(&input).unwrap();
        let first = json["apps"][0].clone();
        let obj = json.as_object_mut().unwrap();
        obj.remove("apps");
        obj.insert("app".into(), first);
        let old: Input = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(old.apps.len(), 1);
        assert_eq!(old.apps[0].id, "com.vinellu.app");
        json.as_object_mut()
            .unwrap()
            .insert("app".into(), serde_json::Value::Null);
        let none: Input = serde_json::from_value(json).unwrap();
        assert!(none.apps.is_empty());
    }

    #[test]
    fn store_links_name_the_app() {
        let play = App::from_store_link(
            "https://play.google.com/store/apps/details?id=com.vinellu.app&hl=pt_BR",
        )
        .unwrap();
        assert_eq!(
            (play.store, play.id.as_str()),
            (AppStore::GooglePlay, "com.vinellu.app")
        );
        let apple =
            App::from_store_link("https://apps.apple.com/br/app/vinellu/id6748123456").unwrap();
        assert_eq!(
            (apple.store, apple.id.as_str()),
            (AppStore::AppStore, "6748123456")
        );
        assert!(App::from_store_link("https://play.google.com/store/apps/dev?id=123").is_none());
        assert!(App::from_store_link("https://vinellu.com/app").is_none());
    }

    #[test]
    fn focus_is_optional_and_checked() {
        assert!(parse_input_toml(MINIMAL).unwrap().focus.is_none());
        let ok = format!(
            "{MINIMAL}\n[focus]\nname = \"BH <> SP\"\nurls = [\"https://vinellu.com/a\", \"https://vinellu.com/b\"]\n"
        );
        let f = parse_input_toml(&ok).unwrap().focus.unwrap();
        assert_eq!((f.name.as_str(), f.urls.len()), ("BH <> SP", 2));
        for bad in [
            "[focus]\nname = \"x\"\nurls = []\n",
            "[focus]\nname = \"x\"\nurls = [\"/a\"]\n",
        ] {
            assert_eq!(err_key(&format!("{MINIMAL}\n{bad}")), "focus.urls");
        }
        let terms = format!(
            "{MINIMAL}\n[focus]\nname = \"x\"\nurls = [\"https://x.com\"]\nterms = [[\"bh\", \"belo horizonte\"], [\"sp\"]]\n"
        );
        assert_eq!(
            parse_input_toml(&terms).unwrap().focus.unwrap().terms.len(),
            2
        );
        let empty_group =
            format!("{MINIMAL}\n[focus]\nname = \"x\"\nurls = [\"https://x.com\"]\nterms = [[]]\n");
        assert_eq!(err_key(&empty_group), "focus.terms");
        let no_name = format!("{MINIMAL}\n[focus]\nname = \"\"\nurls = [\"https://x.com\"]\n");
        assert_eq!(err_key(&no_name), "focus.name");
    }

    #[test]
    fn strategy_is_optional_and_checked() {
        assert!(parse_input_toml(MINIMAL).unwrap().strategy.is_none());
        let ok = format!(
            "{MINIMAL}\n[strategy]\nname = \"need\"\nintent = \"purchase\"\nproducts = [\"https://vinellu.com/a\"]\nmin_share = 80\n"
        );
        let s = parse_input_toml(&ok).unwrap().strategy.unwrap();
        assert_eq!((s.intent, s.min_share), (StrategyIntent::Purchase, 80));
        for (bad, key) in [
            ("products = []\nmin_share = 80", "strategy.products"),
            ("products = [\"/a\"]\nmin_share = 80", "strategy.products"),
            (
                "products = [\"https://vinellu.com/a\"]\nmin_share = 101",
                "strategy.min_share",
            ),
        ] {
            let t = format!("{MINIMAL}\n[strategy]\nname = \"x\"\nintent = \"purchase\"\n{bad}\n");
            assert_eq!(err_key(&t), key, "{bad}");
        }
    }

    #[test]
    fn purchase_under_a_restricted_policy_is_refused() {
        let base = MINIMAL.replace("goal =", "restricted = [\"alcohol\"]\ngoal =");
        let t = format!(
            "{base}\n[strategy]\nname = \"x\"\nintent = \"purchase\"\nproducts = [\"https://vinellu.com/a\"]\nmin_share = 80\n"
        );
        assert_eq!(err_key(&t), "strategy.intent");
    }

    #[test]
    fn strategy_products_match_focus_pages_without_www() {
        let t = format!(
            "{MINIMAL}\n[focus]\nname = \"x\"\nurls = [\"https://vinellu.com/a\"]\n[strategy]\nname = \"x\"\nintent = \"consideration\"\nproducts = [\"https://www.vinellu.com/a/\"]\nmin_share = 80\n"
        );
        assert!(parse_input_toml(&t).is_ok());
    }

    #[test]
    fn strategy_products_must_be_focus_pages() {
        let t = format!(
            "{MINIMAL}\n[focus]\nname = \"x\"\nurls = [\"https://vinellu.com/a\"]\n[strategy]\nname = \"x\"\nintent = \"consideration\"\nproducts = [\"https://vinellu.com/b\"]\nmin_share = 80\n"
        );
        assert_eq!(err_key(&t), "strategy.products");
    }

    fn strategy_dir(product: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "{MINIMAL}\n[catalog]\nfile = \"c.csv\"\n[strategy]\nname = \"x\"\nintent = \"consideration\"\nproducts = [\"{product}\"]\nmin_share = 80\nfile = \"STRATEGY.md\"\n"
        );
        std::fs::write(dir.path().join("business.toml"), toml).unwrap();
        std::fs::write(
            dir.path().join("c.csv"),
            "name,url\nAlamos,https://vinellu.com/a\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("STRATEGY.md"), "Only buyers.").unwrap();
        dir
    }

    #[test]
    fn load_input_matches_products_to_the_catalog_and_reads_the_prose() {
        let dir = strategy_dir("https://www.vinellu.com/a/");
        let input = load_input(&dir.path().join("business.toml")).unwrap();
        let s = input.strategy.as_ref().unwrap();
        assert_eq!(s.prose, "Only buyers.");
        assert_eq!(s.product_ids(&input.catalog), ["alamos"]);

        let dir = strategy_dir("https://vinellu.com/a?id=2");
        assert!(load_input(&dir.path().join("business.toml")).is_err());
        std::fs::write(
            dir.path().join("c.csv"),
            "name,url\nAlamos,https://vinellu.com/a?id=1\n",
        )
        .unwrap();
        assert!(load_input(&dir.path().join("business.toml")).is_err());

        let dir = strategy_dir("https://vinellu.com/zzz");
        match load_input(&dir.path().join("business.toml")) {
            Err(InputError::Invalid { key, message }) => {
                assert_eq!(key, "strategy.products");
                assert!(message.contains("https://vinellu.com/zzz"), "{message}");
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn an_old_workspace_without_strategy_still_loads() {
        let toml = format!(
            "{MINIMAL}\n[strategy]\nname = \"x\"\nintent = \"consideration\"\nproducts = [\"https://vinellu.com/a\"]\nmin_share = 80\n"
        );
        let f = parse_input_toml(&toml).unwrap();
        let input = Input {
            campaign_negatives: Vec::new(),
            business: f.business,
            budget: f.budget,
            export: f.export,
            catalog: Vec::new(),
            research: String::new(),
            logo: None,
            formats: Vec::new(),
            design: String::new(),
            focus: None,
            strategy: f.strategy,
            apps: Vec::new(),
            google_ads: f.google_ads,
            guardrails: f.guardrails,
        };
        let mut json: serde_json::Value = serde_json::to_value(&input).unwrap();
        assert!(json["strategy"].is_object());
        json.as_object_mut().unwrap().remove("strategy");
        let back: Input = serde_json::from_value(json).unwrap();
        assert!(back.strategy.is_none());
    }

    #[test]
    fn the_new_keys_are_optional() {
        let f = parse_input_toml(MINIMAL).unwrap();
        assert!(f.business.third_party_terms.is_empty());
        assert!(f.campaign_negatives.is_empty());
    }

    #[test]
    fn campaign_negatives_default_to_phrase_and_keep_exact() {
        let t = format!(
            "{MINIMAL}\n[campaigns]\nnegatives = [{{ text = \"  free \" }}, {{ text = \"jobs\", match = \"exact\" }}]\n"
        );
        let f = parse_input_toml(&t).unwrap();
        assert!(f.formats.is_empty());
        let got: Vec<_> = f
            .campaign_negatives
            .iter()
            .map(|k| (k.text.as_str(), k.match_type))
            .collect();
        assert_eq!(
            got,
            [("free", MatchType::Phrase), ("jobs", MatchType::Exact)]
        );
    }

    #[test]
    fn campaign_negatives_and_formats_live_together() {
        let t = format!(
            "{MINIMAL}\n[campaigns]\nformats = [\"search\"]\nnegatives = [{{ text = \"free\" }}]\n"
        );
        let f = parse_input_toml(&t).unwrap();
        assert_eq!(f.formats, [CampaignKind::Search]);
        assert_eq!(f.campaign_negatives.len(), 1);
    }

    #[test]
    fn campaign_negatives_are_checked_like_other_lists() {
        let many = (0..51)
            .map(|i| format!("{{ text = \"word{i}\" }}"))
            .collect::<Vec<_>>()
            .join(", ");
        let long = "a".repeat(81);
        let words = ["w"; 11].join(" ");
        let cases = [
            (
                "negatives = [{ text = \"  \" }]".to_string(),
                "campaigns.negatives[0]",
            ),
            (
                format!("negatives = [{{ text = \"{long}\" }}]"),
                "campaigns.negatives[0]",
            ),
            (
                format!("negatives = [{{ text = \"{words}\" }}]"),
                "campaigns.negatives[0]",
            ),
            (
                "negatives = [{ text = \"a, b\" }]".to_string(),
                "campaigns.negatives[0]",
            ),
            (
                "negatives = [{ text = \"Free\" }, { text = \"free \", match = \"exact\" }]"
                    .to_string(),
                "campaigns.negatives[1]",
            ),
            (format!("negatives = [{many}]"), "campaigns.negatives"),
        ];
        for (body, key) in cases {
            let t = format!("{MINIMAL}\n[campaigns]\n{body}\n");
            assert_eq!(err_key(&t), key, "{body}");
        }
    }

    #[test]
    fn a_campaign_negative_takes_only_phrase_or_exact_and_known_keys() {
        for body in [
            "negatives = [{ text = \"free\", match = \"broad\" }]",
            "negatives = [{ text = \"free\", kind = \"x\" }]",
            "negatives = [{ match = \"exact\" }]",
        ] {
            let t = format!("{MINIMAL}\n[campaigns]\n{body}\n");
            assert!(
                matches!(parse_input_toml(&t), Err(InputError::Parse(_))),
                "{body}"
            );
        }
    }

    #[test]
    fn third_party_terms_are_a_checked_list() {
        let ok = with(
            "goal =",
            "third_party_terms = [\"Acme Phone\", \"Beta Pad\"]\ngoal =",
        );
        let f = parse_input_toml(&ok).unwrap();
        assert_eq!(f.business.third_party_terms, ["Acme Phone", "Beta Pad"]);
        for list in ["[\"Acme\", \" \"]", "[\"Acme Phone\", \"acme   PHONE\"]"] {
            let t = with("goal =", &format!("third_party_terms = {list}\ngoal ="));
            let key = err_key(&t);
            assert!(key.starts_with("business.third_party_terms["), "{key}");
        }
        let many = (0..51).map(|i| format!("\"term{i}\"")).collect::<Vec<_>>();
        let t = with(
            "goal =",
            &format!("third_party_terms = [{}]\ngoal =", many.join(", ")),
        );
        assert_eq!(err_key(&t), "business.third_party_terms");
    }

    #[test]
    fn formats_are_optional_and_checked() {
        assert!(parse_input_toml(MINIMAL).unwrap().formats.is_empty());
        let brand = "\n[brand]\nlogo = \"logo.png\"\n";
        let ok = format!("{MINIMAL}{brand}\n[campaigns]\nformats = [\"search\", \"demand_gen\"]\n");
        assert_eq!(
            parse_input_toml(&ok).unwrap().formats,
            [CampaignKind::Search, CampaignKind::DemandGen]
        );
        let cases = [
            format!("{MINIMAL}\n[campaigns]\nformats = [\"demand_gen\"]\n"),
            format!("{MINIMAL}{brand}\n[campaigns]\nformats = [\"performance_max\"]\n"),
            format!("{MINIMAL}\n[campaigns]\nformats = [\"search\", \"search\"]\n"),
            format!("{MINIMAL}\n[campaigns]\nformats = []\n"),
        ];
        for toml in cases {
            assert_eq!(err_key(&toml), "campaigns.formats", "{toml}");
        }
        let bad_name = format!("{MINIMAL}\n[campaigns]\nformats = [\"video\"]\n");
        assert!(matches!(
            parse_input_toml(&bad_name),
            Err(InputError::Parse(_))
        ));
    }

    #[test]
    fn load_input_missing_file_is_io_error() {
        let err = load_input(Path::new("/nonexistent/business.toml")).unwrap_err();
        assert!(matches!(err, InputError::Io(_)));
    }
}
