//! Reports plus the run's account give the performance digest the agents read.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    conversions,
    model::*,
    networks::{self, Network},
    outside::{self, OutsideRows},
    table::ReportKind,
    table::{AD_GROUP, ASSET, CAMPAIGN, DAY, KEYWORD, MATCH, NETWORK, Row, SEARCH_TERM, Table},
};
use crate::{
    google::{
        Account, AdGroup, Campaign, CampaignKind, Cents, MAX_DESCRIPTION_PIN, MAX_HEADLINE_PIN,
        MatchType, contains_word_sequence, normalize,
    },
    input::fold,
};

const ADDED: &[&str] = &["adicionada excluida", "added excluded"];
const REASONS: &[&str] = &["motivos do status", "status reasons"];
const LIVE: &[&str] = &["status da campanha", "campaign status"];
const BUDGET: &[&str] = &["orcamento", "budget"];
const MAX_CPC: &[&str] = &["cpc max", "max cpc"];
const QUALITY: &[&str] = &["indice de qualidade", "quality score", "qual score"];
const STRATEGY: &[&str] = &["tipo de estrategia de lances", "bid strategy type"];
const GROUP_STATUS: &[&str] = &[
    "status do grupo de anuncios",
    "ad group status",
    "status do grupo de recursos",
    "asset group status",
];
/// Exact names: the plain `Status` column of a keywords report is the serving status, such as
/// Eligible or Limited, not Enabled or Paused.
const KEYWORD_STATUS: &[&str] = &["status da palavra chave", "keyword status"];
/// The plain `Status` column of a keywords report, such as `Eligible` or `Campaign paused`.
const SERVING: &[&str] = &["status"];
/// An RSA asset has a type, an app ad asset a field type.
const ASSET_KIND: &[&str] = &[
    "tipo de recurso",
    "asset type",
    "tipo de campo",
    "field type",
];
/// Exact names: the plain `Status` column is the serving status, not Enabled or Paused.
const ASSET_STATUS: &[&str] = &["status do recurso", "asset status"];
/// Unverified against a real export: a cell like `Posição 1` or `Headline 1`.
const ASSET_PIN: &[&str] = &[
    "posicao fixada",
    "pinned position",
    "campo fixado",
    "pinned field",
];
const AD_STATUS: &[&str] = &["status do anuncio", "ad status"];
const AD_ID: &[&str] = &["codigo do anuncio", "id do anuncio", "ad id"];
const AD_TYPE: &[&str] = &["tipo de anuncio", "ad type"];
const AD_STRENGTH: &[&str] = &[
    "qualidade do anuncio",
    "forca do anuncio",
    "eficacia do anuncio",
    "ad strength",
];
const FINAL_URL: &[&str] = &["url final", "final url"];

/// One file of the reports folder: its name and the table, or why it is not a report.
pub type ReportInput = (String, Result<Table, String>);

/// Every report read against the run's campaigns, with each ad group's search terms cut to the
/// `TERMS_PER_GROUP` most expensive: the agents see this, so it stays small.
pub fn digest(files: &[ReportInput], account: &Account) -> Performance {
    let mut p = digest_whole(files, account);
    for g in p.campaigns.iter_mut().flat_map(|c| &mut c.ad_groups) {
        g.search_terms.truncate(TERMS_PER_GROUP);
    }
    p
}

/// `digest` with every search term kept, most expensive first. Nothing after `finish` reads the
/// terms, so cutting them afterwards gives `digest` the same result as cutting inside it.
pub(super) fn digest_whole(files: &[ReportInput], account: &Account) -> Performance {
    let mut p = Performance {
        campaigns: account
            .campaigns
            .iter()
            .map(|c| CampaignPerf {
                name: c.name.clone(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut pass = Pass::default();
    for (i, c) in account.campaigns.iter().enumerate() {
        pass.campaign_at.entry(normalize(&c.name)).or_insert(i);
    }
    for (file, table) in files {
        match table {
            Err(why) => p.unknown_files.push(format!("{file}: {why}")),
            Ok(t) => {
                p.window = p.window.take().or_else(|| t.window.clone());
                p.reports.push(ReportFile {
                    file: file.clone(),
                    kind: t.kind,
                    rows: t.rows().count(),
                    window: t.window.clone(),
                });
                read(&mut p, &mut pass, t, account);
            }
        }
    }
    p.ignored_campaigns = pass.ignored.iter().cloned().collect();
    let windows: BTreeSet<_> = p.reports.iter().filter_map(|r| r.window.as_ref()).collect();
    p.mixed_windows = windows.len() > 1;
    let days = p.window.as_ref().map(|w| w.days);
    let end = p.window.as_ref().and_then(|w| iso_date(&w.end));
    for (i, c) in p.campaigns.iter_mut().enumerate() {
        if !pass.totals.contains(&i)
            && let Some((budget, rank)) = pass.day_lost.get(&i)
        {
            c.lost_to_budget_pct = mean(budget);
            c.lost_to_rank_pct = mean(rank);
        }
        c.days_running = pass
            .first_active
            .get(&i)
            .and_then(|first| days_between(iso_date(first)?, end?));
        finish(c, pass.totals.contains(&i), days, p.mixed_windows);
    }
    mark_untracked(&mut p.campaigns);
    if pass.actions_read {
        conversions::analyse(&mut p.campaigns, account);
    }
    for (i, rows) in &pass.networks {
        let app = account.campaigns[*i].kind == CampaignKind::AppInstalls;
        let c = &mut p.campaigns[*i];
        (c.networks, c.accidental_display_clicks) = networks::summarize(rows, app);
    }
    let rows = pass.outside.into_values().map(|o| o.perf).collect();
    p.outside = outside::summarize(rows, &p.campaigns);
    p.outside_ads = pass.outside_ads.into_values().collect();
    p.idle_budget = idle_budget(&p.campaigns);
    p.missing_reports = missing_reports(&p.reports);
    p
}

/// `2026-10-09`, as day rows and `Window` write a date.
fn iso_date(text: &str) -> Option<time::Date> {
    let mut parts = text.trim().splitn(3, '-').map(str::parse::<u32>);
    let (y, m, d) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    let month = time::Month::try_from(u8::try_from(m).ok()?).ok()?;
    time::Date::from_calendar_date(i32::try_from(y).ok()?, month, u8::try_from(d).ok()?).ok()
}

/// Both days included.
fn days_between(first: time::Date, last: time::Date) -> Option<u32> {
    u32::try_from((last - first).whole_days() + 1).ok()
}

/// Clicks enough to judge and no conversion, while another campaign converts.
fn mark_untracked(campaigns: &mut [CampaignPerf]) {
    if !campaigns.iter().any(|c| c.metrics.conversions > 0.0) {
        return;
    }
    for c in campaigns {
        c.untracked = c.metrics.clicks >= THIN_CLICKS && c.metrics.conversions == 0.0;
    }
}

fn idle_budget(campaigns: &[CampaignPerf]) -> Option<f64> {
    let idle: Vec<f64> = campaigns
        .iter()
        .filter(|c| c.live_status == Some(LiveStatus::Enabled))
        .filter_map(|c| Some((c.budget? - c.avg_daily_cost?).max(0.0)))
        .collect();
    (!idle.is_empty()).then(|| round2(idle.iter().sum()))
}

fn missing_reports(reports: &[ReportFile]) -> Vec<ReportKind> {
    use ReportKind::*;
    let has = |kinds: &[ReportKind]| reports.iter().any(|r| kinds.contains(&r.kind));
    [
        (Campaigns, has(&[Campaigns, CampaignsByDay])),
        (Keywords, has(&[Keywords])),
        (SearchTerms, has(&[SearchTerms])),
        (Assets, has(&[Assets])),
        (Ads, has(&[Ads])),
    ]
    .into_iter()
    .filter(|(_, present)| !present)
    .map(|(kind, _)| kind)
    .collect()
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// What the rows say beyond the digest itself, kept while the files are read.
#[derive(Default)]
struct Pass {
    ignored: BTreeSet<String>,
    /// Campaigns whose totals came from a campaign report, not summed from other rows.
    totals: BTreeSet<usize>,
    /// Lost impression share of every day row, per campaign: budget, then rank.
    day_lost: BTreeMap<usize, (Vec<f64>, Vec<f64>)>,
    /// Latest day read per campaign: its row gives the budget and status.
    latest_day: BTreeMap<usize, String>,
    /// First day with impressions per campaign.
    first_active: BTreeMap<usize, String>,
    /// A conversion action report was read: a campaign with no action in it counted none.
    actions_read: bool,
    /// Rows of the network report per campaign, added up per network at the end.
    networks: BTreeMap<usize, Vec<(Network, Metrics)>>,
    /// What the campaign and by-day reports say of each campaign outside the run, by name.
    outside: BTreeMap<String, OutsideRows>,
    /// The ads report rows of those campaigns, by name. Kept apart from `outside`: a campaign
    /// that only the ads report names has no status, and an entry with none counts toward the cap.
    outside_ads: BTreeMap<String, CampaignPerf>,
    /// `normalize`d campaign name to its place in the account, the first when two share one.
    campaign_at: BTreeMap<String, usize>,
    /// Campaign index and `normalize`d ad group name to the group's place in that campaign.
    group_at: BTreeMap<(usize, String), usize>,
}

impl Pass {
    /// The ads of a campaign outside the run, for `lock_final_urls` alone.
    fn outside_ad(&mut self, name: &str, row: &Row) {
        let c = self
            .outside_ads
            .entry(normalize(name))
            .or_insert_with(|| CampaignPerf {
                name: name.to_string(),
                ..Default::default()
            });
        group(c, &row.text(AD_GROUP)).ads.push(ad(row));
    }

    /// The totals and status of a campaign outside the run. Only the campaign reports are read:
    /// nothing else of it reaches the agents.
    fn outside_row(&mut self, kind: ReportKind, name: &str, row: &Row) {
        if kind == ReportKind::Ads {
            self.outside_ad(name, row);
            return;
        }
        if !matches!(kind, ReportKind::Campaigns | ReportKind::CampaignsByDay) {
            return;
        }
        let o = self
            .outside
            .entry(normalize(name))
            .or_insert_with(|| OutsideRows {
                perf: CampaignPerf {
                    name: name.to_string(),
                    ..Default::default()
                },
                ..Default::default()
            });
        if kind == ReportKind::Campaigns {
            campaign_row(&mut o.perf, row);
            o.has_totals = true;
            return;
        }
        if !o.has_totals {
            o.perf.metrics.add(&metrics(row));
        }
        let day = row.text(DAY);
        if !o.has_totals && !day.is_empty() && o.latest_day <= day {
            status(&mut o.perf, row);
            o.latest_day = day;
        }
    }
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty())
        .then(|| (values.iter().sum::<f64>() / values.len() as f64 * 100.0).round() / 100.0)
}

fn read(p: &mut Performance, pass: &mut Pass, t: &Table, account: &Account) {
    use super::table::ReportKind::*;
    for row in t.rows() {
        let name = row.text(CAMPAIGN);
        let Some(ci) = pass.campaign_at.get(&normalize(&name)).copied() else {
            if !name.is_empty() {
                pass.outside_row(t.kind, &name, &row);
                pass.ignored.insert(name);
            }
            continue;
        };
        let campaign = &account.campaigns[ci];
        let c = &mut p.campaigns[ci];
        match t.kind {
            Campaigns => {
                campaign_row(c, &row);
                pass.totals.insert(ci);
            }
            CampaignsByDay => {
                let has_totals = pass.totals.contains(&ci);
                day_row(c, &row, has_totals, pass.day_lost.entry(ci).or_default());
                let day = row.text(DAY);
                if day.is_empty() {
                    continue;
                }
                if !has_totals && pass.latest_day.get(&ci).is_none_or(|d| *d <= day) {
                    status(c, &row);
                    pass.latest_day.insert(ci, day.clone());
                }
                if metrics(&row).impressions > 0 {
                    let first = pass.first_active.entry(ci).or_insert_with(|| day.clone());
                    if day < *first {
                        *first = day;
                    }
                }
            }
            Keywords => group_in(&mut pass.group_at, ci, c, &row.text(AD_GROUP))
                .keywords
                .push(keyword(&row)),
            SearchTerms => {
                let g = row.text(AD_GROUP);
                let term = term(&row, campaign, &g);
                group_in(&mut pass.group_at, ci, c, &g)
                    .search_terms
                    .push(term);
            }
            Assets => group_in(&mut pass.group_at, ci, c, &row.text(AD_GROUP))
                .assets
                .push(asset(&row)),
            Ads => group_in(&mut pass.group_at, ci, c, &row.text(AD_GROUP))
                .ads
                .push(ad(&row)),
            ConversionActions => {
                pass.actions_read = true;
                conversions::add_row(c, &row);
            }
            Networks => pass
                .networks
                .entry(ci)
                .or_default()
                .push((Network::of(&row.text(NETWORK)), metrics(&row))),
            AdGroups => {
                let g = group_in(&mut pass.group_at, ci, c, &row.text(AD_GROUP));
                g.metrics = Some(metrics(&row));
                g.live_status = live_status(&row.text(GROUP_STATUS));
            }
        }
    }
}

/// `group` through the index of `Pass`, so a campaign with hundreds of ad groups is not scanned
/// once per row.
fn group_in<'a>(
    at: &mut BTreeMap<(usize, String), usize>,
    ci: usize,
    c: &'a mut CampaignPerf,
    name: &str,
) -> &'a mut AdGroupPerf {
    let i = *at.entry((ci, normalize(name))).or_insert_with(|| {
        c.ad_groups.push(AdGroupPerf {
            name: name.to_string(),
            ..Default::default()
        });
        c.ad_groups.len() - 1
    });
    &mut c.ad_groups[i]
}

fn group<'a>(c: &'a mut CampaignPerf, name: &str) -> &'a mut AdGroupPerf {
    let key = normalize(name);
    let at = match c.ad_groups.iter().position(|g| normalize(&g.name) == key) {
        Some(i) => i,
        None => {
            c.ad_groups.push(AdGroupPerf {
                name: name.to_string(),
                ..Default::default()
            });
            c.ad_groups.len() - 1
        }
    };
    &mut c.ad_groups[at]
}

fn metrics(row: &Row) -> Metrics {
    let n = |names: &[&str]| row.number(names).unwrap_or(0.0);
    let mut m = Metrics {
        impressions: n(&["impr", "impressions", "impressoes"]) as u64,
        clicks: n(&["cliques", "clicks"]) as u64,
        cost: n(&["custo", "cost"]),
        conversions: n(&["conversoes", "conversions"]),
        conversion_value: n(&["valor conv", "conv value", "conversion value"]),
        ..Default::default()
    };
    m.derive();
    m
}

fn campaign_row(c: &mut CampaignPerf, row: &Row) {
    status(c, row);
    c.metrics = metrics(row);
    c.lost_to_budget_pct = lost_budget(row).or(c.lost_to_budget_pct);
    c.lost_to_rank_pct = lost_rank(row).or(c.lost_to_rank_pct);
}

fn status(c: &mut CampaignPerf, row: &Row) {
    c.live_status = live_status(&row.text(LIVE));
    c.status_reasons = row.text(REASONS);
    c.budget = row.number(BUDGET);
    c.bid_strategy = row.text(STRATEGY);
}

/// A day row adds to the totals only when no campaign report gave them. Its lost share is kept
/// to average over the days: the last day alone would say nothing about the period.
fn day_row(c: &mut CampaignPerf, row: &Row, has_totals: bool, lost: &mut (Vec<f64>, Vec<f64>)) {
    if !has_totals {
        c.metrics.add(&metrics(row));
    }
    if row.text(DAY).is_empty() {
        return;
    }
    lost.0.extend(lost_budget(row));
    lost.1.extend(lost_rank(row));
}

fn lost_budget(row: &Row) -> Option<f64> {
    row.number_words(&[
        &["perdidas", "orcamento"],
        &["perdida", "orcamento"],
        &["lost", "budget"],
    ])
}

fn lost_rank(row: &Row) -> Option<f64> {
    row.number_words(&[
        &["perdidas", "classificacao"],
        &["perdida", "classificacao"],
        &["lost", "rank"],
    ])
}

fn live_status(text: &str) -> Option<LiveStatus> {
    let t = fold(text);
    if t.starts_with("ativ") || t.starts_with("enabled") || t.starts_with("active") {
        Some(LiveStatus::Enabled)
    } else if t.starts_with("paus") {
        Some(LiveStatus::Paused)
    } else if t.starts_with("remov") {
        Some(LiveStatus::Removed)
    } else {
        None
    }
}

pub(crate) fn match_type(text: &str) -> Option<ReportedMatch> {
    let t = fold(text);
    if t.contains("frase") || t.contains("phrase") {
        Some(ReportedMatch::Phrase)
    } else if t.contains("exat") || t.contains("exact") {
        Some(ReportedMatch::Exact)
    } else if (t.contains("ampla") || t.contains("broad")) && !t.contains("modif") {
        Some(ReportedMatch::Broad)
    } else {
        None
    }
}

/// `Campanha pausada`, `Campaign paused`, `Grupo de anúncios removido`, `Ended`: the keyword
/// cannot serve whatever its own status says.
fn not_serving(text: &str) -> bool {
    let t = fold(text);
    ["paus", "remov", "encerr", "ended"]
        .iter()
        .any(|w| t.contains(w))
}

fn keyword(row: &Row) -> KeywordPerf {
    let reasons = row.text(REASONS);
    let quality_score = row.number(QUALITY);
    KeywordPerf {
        // Google writes phrase keywords in quotes and exact ones in brackets.
        text: normalize(row.text(KEYWORD).trim_matches(['"', '[', ']'])),
        match_type: match_type(&row.text(MATCH)),
        live_status: live_status(&row.text(KEYWORD_STATUS)),
        not_serving: not_serving(&row.text(SERVING)),
        signals: signals(&reasons, quality_score),
        status_reasons: reasons,
        max_cpc: row.number(MAX_CPC),
        quality_score,
        first_page_bid: row.number_words(&[&["primeira", "pagina"], &["first", "page"]]),
        top_of_page_bid: row.number_words(&[&["topo", "pagina"], &["top", "page"]]),
        metrics: metrics(row),
    }
}

fn signals(reasons: &str, quality_score: Option<f64>) -> Vec<Signal> {
    let r = fold(reasons);
    let mut out = Vec::new();
    if r.contains("primeira pagina") || r.contains("first page") {
        out.push(Signal::BelowFirstPage);
    }
    if r.contains("raramente") || r.contains("rarely") {
        out.push(Signal::RarelyShown);
    }
    let low = r.contains("baixa qualidade") || r.contains("low quality");
    if low || quality_score.is_some_and(|q| q <= 4.0) {
        out.push(Signal::LowQuality);
    }
    out
}

fn term(row: &Row, campaign: &Campaign, group_name: &str) -> TermPerf {
    let text = normalize(&row.text(SEARCH_TERM));
    let ag = campaign
        .ad_groups
        .iter()
        .find(|g| normalize(&g.name) == normalize(group_name));
    let added = fold(&row.text(ADDED));
    let state = if ag.is_some_and(|g| g.keywords.iter().any(|k| k.text == text)) {
        TermState::Keyword
    } else if blocked(campaign, ag, &text) {
        TermState::Negative
    } else if added.contains("exclu") {
        TermState::Excluded
    } else if added.contains("adicion") || added.contains("added") {
        TermState::Keyword
    } else {
        TermState::New
    };
    TermPerf {
        text,
        match_type: row.text(MATCH),
        state,
        metrics: metrics(row),
    }
}

fn blocked(c: &Campaign, ag: Option<&AdGroup>, term: &str) -> bool {
    c.negatives
        .iter()
        .chain(ag.map(|g| g.negatives.as_slice()).unwrap_or_default())
        .any(|n| match n.match_type {
            MatchType::Phrase => contains_word_sequence(term, &normalize(&n.text)),
            MatchType::Exact => normalize(&n.text) == term,
        })
}

fn asset(row: &Row) -> AssetPerf {
    let m = metrics(row);
    let label_text = row.text_words(&[&["desempenho"], &["performance"]]);
    AssetPerf {
        text: row.text(ASSET),
        kind: row.text(ASSET_KIND),
        label: AssetLabel::parse(&label_text),
        label_text,
        impressions: m.impressions,
        clicks: m.clicks,
        cost: cents(m.cost),
        conversions: m.conversions,
        ctr_pct: m.ctr_pct,
        pinned: pin(&row.text(ASSET_PIN), asset_pin_max(&row.text(ASSET_KIND))),
        status: live_status(&row.text(ASSET_STATUS)),
    }
}

fn ad(row: &Row) -> AdPerf {
    let texts = |patterns: &[&str], pins: &[&str], max: u8| -> Vec<AdText> {
        let pins = row.numbered(pins);
        row.numbered(patterns)
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(n, text)| AdText {
                text,
                pin: pins
                    .iter()
                    .find(|(m, _)| *m == n)
                    .and_then(|(_, p)| pin(p, max)),
            })
            .collect()
    };
    AdPerf {
        id: row.text(AD_ID),
        status: live_status(&row.text(AD_STATUS)),
        ad_type: row.text(AD_TYPE),
        ad_strength: AdStrength::parse(&row.text(AD_STRENGTH)),
        final_url: row.text(FINAL_URL),
        headlines: texts(
            &["titulo {}", "headline {}"],
            &["posicao do titulo {}", "headline {} position"],
            MAX_HEADLINE_PIN,
        ),
        descriptions: texts(
            &["descricao {}", "description {}"],
            &["posicao da descricao {}", "description {} position"],
            MAX_DESCRIPTION_PIN,
        ),
        metrics: metrics(row),
    }
}

/// The position in a pin cell (`1`, `Posição 2`, `Headline 3`), when Google has it: 1 to `max`.
/// The digits of the cell read as one number, so `Posição 12` is no position.
fn pin(cell: &str, max: u8) -> Option<u8> {
    let digits: String = cell.chars().filter(char::is_ascii_digit).collect();
    digits.parse::<u8>().ok().filter(|n| (1..=max).contains(n))
}

/// Descriptions pin to 1 or 2, every other asset text to 1 to 3.
fn asset_pin_max(kind: &str) -> u8 {
    if fold(kind).contains("descri") {
        MAX_DESCRIPTION_PIN
    } else {
        MAX_HEADLINE_PIN
    }
}

fn cents(units: f64) -> Cents {
    Cents((units.max(0.0) * 100.0).round() as u64)
}

/// Enabled and going nowhere: Google says it has no ads, or a week passed without one impression.
fn stalled(c: &CampaignPerf, days: Option<u32>) -> bool {
    if c.live_status != Some(LiveStatus::Enabled) {
        return false;
    }
    let reasons = fold(&c.status_reasons);
    let no_ads = reasons.contains("nenhum anuncio") || reasons.contains("no ads");
    let silent = c.metrics.impressions == 0 && days.is_some_and(|d| d >= STALLED_DAYS);
    no_ads || silent
}

/// Campaign totals from its groups: the ad group report when it has them, else the keywords.
fn sum_groups(groups: &[AdGroupPerf]) -> Metrics {
    let mut sum = Metrics::default();
    for g in groups {
        sum.add(&g.totals());
    }
    sum
}

/// Totals, the thin flag, hidden term cost, and the term list sorted by cost.
fn finish(c: &mut CampaignPerf, has_totals: bool, days: Option<u32>, mixed_windows: bool) {
    let empty = c.metrics.impressions == 0 && c.metrics.clicks == 0 && c.metrics.cost == 0.0;
    if !has_totals && empty {
        c.metrics = sum_groups(&c.ad_groups);
    }
    let days = c.days_running.or(days);
    if let Some(d) = days.filter(|d| *d > 0) {
        let avg = round2(c.metrics.cost / f64::from(d));
        c.avg_daily_cost = Some(avg);
        c.budget_use_pct = c
            .budget
            .filter(|b| *b > 0.0)
            .map(|b| round2(avg / b * 100.0));
    }
    c.stalled = stalled(c, days);
    let short = days.is_some_and(|d| d < THIN_DAYS) || c.metrics.clicks < THIN_CLICKS;
    c.thin = !c.stalled && c.metrics.conversions < JUDGE_CONVERSIONS && short;
    let listed: f64 = c
        .ad_groups
        .iter()
        .flat_map(|g| &g.search_terms)
        .map(|t| t.metrics.cost)
        .sum();
    let any_terms = c.ad_groups.iter().any(|g| !g.search_terms.is_empty());
    // Campaign cost minus term cost only means something when both cover the same days.
    if has_totals && any_terms && !mixed_windows {
        c.hidden_terms_cost = Some(((c.metrics.cost - listed).max(0.0) * 100.0).round() / 100.0);
    }
    for g in &mut c.ad_groups {
        g.search_terms_total = g.search_terms.len();
        g.cost_without_conversions = g
            .search_terms
            .iter()
            .filter(|t| t.metrics.conversions == 0.0)
            .map(|t| t.metrics.cost)
            .sum();
        g.search_terms.sort_by(|a, b| {
            b.metrics
                .cost
                .total_cmp(&a.metrics.cost)
                .then(b.metrics.impressions.cmp(&a.metrics.impressions))
        });
    }
}
