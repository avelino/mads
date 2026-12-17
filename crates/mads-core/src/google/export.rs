use super::{
    Account, AdGroup, BidStrategy, Campaign, Dropped, Keyword, MatchType, SEARCH_NETWORKS,
    dropped_items, held_ads, live_rsa, merge_rsa, merged_or_plain, normalize, paused_in_reports,
    position_columns, unimported_in_reports,
};
use crate::input::{Guardrails, Input};
use crate::perf::Live;

/// Directory of the web bulk upload files under the platform directory. Editor never imports
/// them: `editor/account.csv` already holds the same Search campaigns.
pub const BULK_DIR: &str = "bulk";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("brand kit is missing")]
    MissingBrandKit,
    #[error("{0} needs a Google Ads bulk upload template that is not verified yet")]
    PendingTemplate(String),
    #[error("csv write failed: {0}")]
    Csv(String),
    #[error("xlsx write failed: {0}")]
    Xlsx(String),
    #[error("automation package over capacity: {0}")]
    Capacity(String),
    #[error("automation package: the campaign row '{0}' has no key")]
    CampaignKey(String),
}

impl From<csv::Error> for ExportError {
    fn from(e: csv::Error) -> Self {
        ExportError::Csv(e.to_string())
    }
}

const CAMPAIGN_HEADER: &[&str] = &[
    "Row Type",
    "Action",
    "Campaign status",
    "Campaign",
    "Campaign type",
    "Networks",
    "Budget",
    "Budget type",
    "Bid strategy type",
    "Language",
    "Location",
    "Final URL suffix",
    "EU political ads",
];
const AD_GROUP_HEADER: &[&str] = &[
    "Row Type",
    "Action",
    "Ad group status",
    "Campaign",
    "Ad group",
    "Ad group type",
    "Default max. CPC",
];
const KEYWORD_HEADER: &[&str] = &[
    "Row Type",
    "Action",
    "Keyword status",
    "Campaign",
    "Ad group",
    "Keyword",
    "Type",
];
const NEGATIVE_HEADER: &[&str] = &[
    "Row Type",
    "Action",
    "Keyword status",
    "Level",
    "Campaign",
    "Ad group",
    "Negative keyword",
    "Type",
];

pub(crate) struct Sheet {
    writer: csv::Writer<Vec<u8>>,
}

impl Sheet {
    pub(crate) fn new<S: AsRef<[u8]>>(header: &[S]) -> Result<Self, ExportError> {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .quote_style(csv::QuoteStyle::Necessary)
            .from_writer(Vec::new());
        writer.write_record(header)?;
        Ok(Self { writer })
    }

    pub(crate) fn row<I, S>(&mut self, fields: I) -> Result<(), ExportError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<[u8]>,
    {
        Ok(self.writer.write_record(fields)?)
    }

    pub(crate) fn finish(self, name: &'static str) -> Result<CsvFile, ExportError> {
        let bytes = self
            .writer
            .into_inner()
            .map_err(|e| ExportError::Csv(e.to_string()))?;
        Ok(CsvFile {
            name: name.to_string(),
            bytes,
        })
    }
}

/// A campaign the web bulk upload carries: Search on Manual CPC. Search on Maximize clicks has no
/// verified cap column in the bulk upload, so only the Editor file carries it.
pub(crate) fn in_bulk(c: &Campaign) -> bool {
    !c.kind.has_images() && !matches!(c.bid_strategy, BidStrategy::MaximizeClicks { .. })
}

/// Search campaigns export only Manual CPC until the bulk templates of the others are verified.
fn bid_label(c: &Campaign) -> Result<&'static str, ExportError> {
    match c.bid_strategy {
        BidStrategy::ManualCpc => Ok(c.bid_strategy.label()),
        other => Err(ExportError::PendingTemplate(other.label().into())),
    }
}

/// The Bid strategy type cell. Empty when the live account bids unlike the plan: the strategy was
/// changed in Google Ads, and a bulk upload that names one would overwrite it.
fn bid_cell(c: &Campaign, live: Option<&Live>) -> Result<&'static str, ExportError> {
    let label = bid_label(c)?;
    let by_hand = live
        .and_then(|l| l.performance.campaign(&c.name))
        .is_some_and(|p| p.bids_unlike(label));
    Ok(if by_hand { "" } else { label })
}

fn match_label(m: MatchType) -> &'static str {
    match m {
        MatchType::Phrase => "Phrase match",
        MatchType::Exact => "Exact match",
    }
}

/// Negatives of one ad group as rows: campaign level first, then the ad group's own, no duplicates.
/// Campaign-level rows need a bulk template that is not verified, so they are expanded per ad group.
pub(crate) fn effective_negatives<'a>(c: &'a Campaign, ag: &'a AdGroup) -> Vec<&'a Keyword> {
    let mut seen = std::collections::BTreeSet::new();
    c.negatives
        .iter()
        .chain(&ag.negatives)
        .filter(|n| seen.insert((normalize(&n.text), n.match_type == MatchType::Exact)))
        .collect()
}

/// How many campaign negatives the Search campaigns have and how many rows file 4 writes for them
/// and the ad group negatives. The report shows both, since the expansion repeats each campaign
/// negative in every group.
pub(crate) fn bulk_negative_counts(account: &Account) -> (usize, usize) {
    account
        .campaigns
        .iter()
        .filter(|c| !c.kind.has_images())
        .fold((0, 0), |(campaign, rows), c| {
            let written = c
                .ad_groups
                .iter()
                .map(|ag| effective_negatives(c, ag).len())
                .sum::<usize>();
            (campaign + c.negatives.len(), rows + written)
        })
}

/// Files 1 to 5 of the Google Ads bulk upload set, in upload order, under `bulk/`. Search
/// campaigns on Manual CPC only: without one there is no file. `live` is the account as Google Ads has it, so a
/// bid strategy changed there is left out of the campaign file.
pub fn export_csvs(
    input: &Input,
    account: &Account,
    live: Option<&Live>,
) -> Result<Vec<CsvFile>, ExportError> {
    if !account.campaigns.iter().any(in_bulk) {
        return Ok(Vec::new());
    }
    let kit = account
        .brand_kit
        .as_ref()
        .ok_or(ExportError::MissingBrandKit)?;
    let comma = input.export.decimal_comma;
    let (status, language) = (
        input.export.status.as_str(),
        input.business.language_primary(),
    );
    let location = input.business.locations_cell();
    let eu = if input.export.eu_political_ads {
        "Yes"
    } else {
        "No"
    };

    let mut campaigns = Sheet::new(CAMPAIGN_HEADER)?;
    let mut groups = Sheet::new(AD_GROUP_HEADER)?;
    let mut keywords = Sheet::new(KEYWORD_HEADER)?;
    let mut negatives = Sheet::new(NEGATIVE_HEADER)?;
    let mut ads: Vec<Vec<String>> = Vec::new();
    let held = live
        .map(|l| held_ads(l, &input.guardrails, account))
        .unwrap_or_default();

    for c in account.campaigns.iter().filter(|c| in_bulk(c)) {
        // A campaign the run keeps only for some groups (--only-group) gets no campaign row.
        let group_only = live.is_some_and(|l| l.performance.scope.group_only(&c.name));
        if !group_only {
            let suffix = input.export.url_suffix.replace("{mads_campaign}", &c.slug);
            let budget = c.daily_budget.format_budget(comma);
            campaigns.row([
                "Campaign",
                "Add",
                status,
                &c.name,
                "Search",
                SEARCH_NETWORKS,
                &budget,
                "Daily",
                bid_cell(c, live)?,
                language,
                &location,
                &suffix,
                eu,
            ])?;
        }
        for ag in &c.ad_groups {
            groups.row([
                "Ad group",
                "Add",
                "Enabled",
                &c.name,
                &ag.name,
                "Standard",
                &ag.default_cpc.format_cpc(comma),
            ])?;
            for k in &ag.keywords {
                if live.is_some_and(|l| unimported_in_reports(l, &c.name, &ag.name, k)) {
                    continue;
                }
                let status = if live.is_some_and(|l| paused_in_reports(l, &c.name, &ag.name, k)) {
                    "Paused"
                } else {
                    "Enabled"
                };
                keywords.row([
                    "Keyword",
                    "Add",
                    status,
                    &c.name,
                    &ag.name,
                    &k.text,
                    match_label(k.match_type),
                ])?;
            }
            let own: Vec<&Keyword> = ag.negatives.iter().collect();
            let negs = if group_only {
                own
            } else {
                effective_negatives(c, ag)
            };
            for n in negs {
                negatives.row([
                    "Negative keyword",
                    "Add",
                    "Enabled",
                    "Ad group",
                    &c.name,
                    &ag.name,
                    &n.text,
                    match_label(n.match_type),
                ])?;
            }
            if held.contains(&(normalize(&c.name), normalize(&ag.name))) {
                continue;
            }
            ads.push(ad_row(
                &c.name,
                (&ag.name, &ag.final_url),
                "Add",
                "Enabled",
                &merge_rsa(&ag.rsa, kit),
            ));
        }
    }
    ads.extend(paused_ads(live, &input.guardrails, account));
    let ads = ads_sheet(ads)?;
    Ok(vec![
        campaigns.finish("bulk/1-campaign.csv")?,
        groups.finish("bulk/2-ad-groups.csv")?,
        keywords.finish("bulk/3-keywords.csv")?,
        negatives.finish("bulk/4-negative-keywords.csv")?,
        ads,
    ])
}

fn ads_header() -> Vec<String> {
    let mut h: Vec<String> = [
        "Row Type",
        "Action",
        "Ad status",
        "Campaign",
        "Ad group",
        "Ad type",
    ]
    .map(String::from)
    .into();
    h.extend((1..=15).map(|i| format!("Headline {i}")));
    h.extend((1..=4).map(|i| format!("Description {i}")));
    h.extend(["Path 1", "Path 2", "Final URL"].map(String::from));
    h
}

/// Cells before the position columns: the ones of `ads_header`.
const AD_COLUMNS: usize = 28;

/// File 5. The position columns come after Final URL and only when some ad pins a text, so the
/// file of a run without pins keeps the reference header.
fn ads_sheet(rows: Vec<Vec<String>>) -> Result<CsvFile, ExportError> {
    let pinned = rows
        .iter()
        .any(|r| r[AD_COLUMNS..].iter().any(|c| !c.is_empty()));
    let mut header = ads_header();
    if pinned {
        header.extend(position_columns());
    }
    let mut sheet = Sheet::new(&header)?;
    for mut row in rows {
        row.truncate(header.len());
        sheet.row(row)?;
    }
    sheet.finish("bulk/5-responsive-search-ads.csv")
}

/// Rows that pause the ads the live account serves and the new plan replaced and judged bad
/// (`Dropped::Ad`). Importing the new ad adds it next to the old one, so the old one is named by
/// the content it was exported with. A Search ad replaced as a test (`Dropped::AdTest`) gets no
/// row: both serve. A rewrite held back (`Dropped::AdHeld`) gets none either, and `export_csvs`
/// leaves its new ad out.
fn paused_ads(live: Option<&Live>, g: &Guardrails, account: &Account) -> Vec<Vec<String>> {
    let Some(live) = live else {
        return Vec::new();
    };
    dropped_items(live, g, account)
        .into_iter()
        .filter_map(|d| match d {
            Dropped::Ad {
                campaign,
                group,
                kit,
            } if in_bulk(campaign) => {
                let ad = merged_or_plain(&group.rsa, kit);
                let at = (&group.name, &group.final_url);
                Some(ad_row(&campaign.name, at, "Edit", "Paused", &ad))
            }
            Dropped::LiveAd {
                campaign,
                group,
                ad,
            } if in_bulk(campaign) => {
                let url = if ad.final_url.is_empty() {
                    &group.final_url
                } else {
                    &ad.final_url
                };
                let at = (&group.name, url);
                Some(ad_row(&campaign.name, at, "Edit", "Paused", &live_rsa(ad)))
            }
            _ => None,
        })
        .collect()
}

fn ad_row(
    campaign: &str,
    (group, url): (&String, &String),
    action: &str,
    status: &str,
    ad: &super::MergedRsa,
) -> Vec<String> {
    let mut row: Vec<String> = [
        "Ad",
        action,
        status,
        campaign,
        group,
        "Responsive search ad",
    ]
    .map(String::from)
    .into();
    row.extend((0..15).map(|i| ad.headlines.get(i).cloned().unwrap_or_default()));
    row.extend((0..4).map(|i| ad.descriptions.get(i).cloned().unwrap_or_default()));
    row.push(ad.path1.clone().unwrap_or_default());
    row.push(ad.path2.clone().unwrap_or_default());
    row.push(url.clone());
    let position = |p: Option<&Option<u8>>| {
        p.copied()
            .flatten()
            .map(|n| n.to_string())
            .unwrap_or_default()
    };
    row.extend((0..15).map(|i| position(ad.headline_pins.get(i))));
    row.extend((0..4).map(|i| position(ad.description_pins.get(i))));
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::*;
    use crate::input::{Budget, Business, ExportConfig, ExportStatus, Input};

    fn input() -> Input {
        Input {
            campaign_negatives: Vec::new(),
            logo: None,
            formats: Vec::new(),
            design: String::new(),
            focus: None,
            strategy: None,
            apps: Vec::new(),
            google_ads: Default::default(),
            guardrails: Default::default(),
            business: Business {
                third_party_terms: Vec::new(),
                name: "Acme".into(),
                url: "https://acme.com".into(),
                language: "en-US".into(),
                locations: vec!["United States".into()],
                goal: "g".into(),
                description: "d".repeat(30),
                conversion_tracking: false,
                restricted: vec![],
                brand_terms: vec!["acme".into()],
                competitors: vec![],
                avoid: vec![],
                pages: vec![],
            },
            budget: Budget {
                daily: Cents(3750),
                currency: "USD".into(),
                max_cpc: None,
                target_cpa: None,
                target_cpi: None,
                target_cpa_in_app: None,
            },
            export: ExportConfig {
                status: ExportStatus::Enabled,
                url_suffix: "utm_campaign={mads_campaign}&utm_term={keyword}".into(),
                eu_political_ads: true,
                decimal_comma: false,
            },
            research: String::new(),
            catalog: vec![],
        }
    }

    fn kw(t: &str, m: MatchType) -> Keyword {
        Keyword {
            text: t.into(),
            match_type: m,
        }
    }

    fn account() -> Account {
        Account {
            brand_kit: Some(BrandKit {
                differentiators: Vec::new(),
                headlines: vec!["Kit headline".into()],
                descriptions: vec!["Kit, with comma".into()],
            }),
            campaigns: vec![Campaign {
                app_store: None,
                kind: Default::default(),
                asset_groups: Vec::new(),
                name: "Acme - Brand".into(),
                slug: "acme-brand".into(),
                intent: Intent::Brand,
                daily_budget: Cents(3750),
                bid_strategy: BidStrategy::ManualCpc,
                rationale: String::new(),
                planned_ad_groups: vec![],
                ad_groups: vec![AdGroup {
                    main_keyword: String::new(),
                    name: "g1".into(),
                    default_cpc: Cents(150),
                    cpc_rationale: String::new(),
                    final_url: "https://acme.com/x".into(),
                    keywords: vec![kw("acme", MatchType::Phrase)],
                    negatives: vec![kw("free", MatchType::Phrase)],
                    rsa: Rsa {
                        headlines: vec!["H1".into()],
                        descriptions: vec!["D1".into()],
                        path1: None,
                        path2: None,
                        ..Default::default()
                    },
                }],
                negatives: vec![kw("jobs", MatchType::Phrase), kw("free", MatchType::Phrase)],
                assets: None,
            }],
        }
    }

    fn file<'a>(files: &'a [CsvFile], name: &str) -> &'a str {
        std::str::from_utf8(&files.iter().find(|f| f.name == name).unwrap().bytes).unwrap()
    }

    #[test]
    fn campaign_row_uses_config_and_replaces_slug_placeholder() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        let rows: Vec<&str> = file(&files, "bulk/1-campaign.csv").split("\r\n").collect();
        assert_eq!(
            rows[1],
            "Campaign,Add,Enabled,Acme - Brand,Search,Google search,37.50,Daily,Manual CPC,en,United States,utm_campaign=acme-brand&utm_term={keyword},Yes"
        );
    }

    #[test]
    fn several_locations_share_the_cell_separated_by_semicolons() {
        let mut input = input();
        input.business.locations = vec![
            "Belo Horizonte,State of Minas Gerais,Brazil".into(),
            "Sao Paulo,State of Sao Paulo,Brazil".into(),
        ];
        let files = export_csvs(&input, &account(), None).unwrap();
        let rows: Vec<&str> = file(&files, "bulk/1-campaign.csv").split("\r\n").collect();
        assert!(
            rows[1].contains(
                ",\"Belo Horizonte,State of Minas Gerais,Brazil;Sao Paulo,State of Sao Paulo,Brazil\","
            ),
            "{}",
            rows[1]
        );
    }

    #[test]
    fn every_record_ends_with_crlf_and_there_is_no_bom() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        for f in &files {
            assert!(f.bytes.ends_with(b"\r\n"), "{}", f.name);
            assert!(!f.bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "{}", f.name);
            assert!(
                !String::from_utf8_lossy(&f.bytes)
                    .replace("\r\n", "")
                    .contains('\n'),
                "{}",
                f.name
            );
        }
    }

    #[test]
    fn campaign_negatives_are_expanded_into_ad_group_rows_without_duplicates() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        let text = file(&files, "bulk/4-negative-keywords.csv");
        let rows: Vec<&str> = text.trim_end().split("\r\n").skip(1).collect();
        assert_eq!(
            rows,
            [
                "Negative keyword,Add,Enabled,Ad group,Acme - Brand,g1,jobs,Phrase match",
                "Negative keyword,Add,Enabled,Ad group,Acme - Brand,g1,free,Phrase match",
            ]
        );
    }

    #[test]
    fn negative_counts_match_the_rows_of_file_4() {
        let mut a = account();
        let mut second = a.campaigns[0].ad_groups[0].clone();
        second.name = "g2".into();
        second.negatives = vec![kw("jobs", MatchType::Phrase), kw("cheap", MatchType::Exact)];
        a.campaigns[0].ad_groups.push(second);
        let files = export_csvs(&input(), &a, None).unwrap();
        let written = file(&files, "bulk/4-negative-keywords.csv")
            .trim_end()
            .split("\r\n")
            .skip(1)
            .count();
        assert_eq!(written, 5);
        assert_eq!(bulk_negative_counts(&a), (2, written));
    }

    #[test]
    fn rsa_row_merges_brand_kit_and_leaves_unused_cells_empty() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        let text = file(&files, "bulk/5-responsive-search-ads.csv");
        let row = text.split("\r\n").nth(1).unwrap();
        assert!(
            row.starts_with("Ad,Add,Enabled,Acme - Brand,g1,Responsive search ad,"),
            "{row}"
        );
        assert!(row.ends_with("https://acme.com/x"));
        assert!(row.contains("Kit headline"));
        assert!(row.contains("\"Kit, with comma\""));
    }

    #[test]
    fn cpc_uses_decimal_setting() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        assert!(file(&files, "bulk/2-ad-groups.csv").contains("Standard,1.50"));
        let mut inp = input();
        inp.export.decimal_comma = true;
        let files = export_csvs(&inp, &account(), None).unwrap();
        assert!(file(&files, "bulk/2-ad-groups.csv").contains("Standard,\"1,50\""));
    }

    #[test]
    fn missing_brand_kit_is_an_error() {
        let mut a = account();
        a.brand_kit = None;
        assert_eq!(
            export_csvs(&input(), &a, None).unwrap_err(),
            ExportError::MissingBrandKit
        );
    }

    #[test]
    fn bid_strategies_without_a_verified_template_are_rejected() {
        let mut a = account();
        a.campaigns[0].bid_strategy = BidStrategy::MaximizeConversions;
        assert!(matches!(
            export_csvs(&input(), &a, None).unwrap_err(),
            ExportError::PendingTemplate(_)
        ));
    }

    #[test]
    fn a_search_maximize_clicks_campaign_is_left_out_of_the_bulk_files() {
        let mut a = account();
        a.campaigns[0].bid_strategy = BidStrategy::MaximizeClicks {
            max_cpc: Some(Cents(120)),
        };
        assert!(export_csvs(&input(), &a, None).unwrap().is_empty());
        let mut kept = a.campaigns[0].clone();
        kept.name = "Acme - Kept".into();
        kept.bid_strategy = BidStrategy::ManualCpc;
        a.campaigns.push(kept);
        let files = export_csvs(&input(), &a, None).unwrap();
        assert_eq!(files.len(), 5);
        for f in &files {
            let text = String::from_utf8_lossy(&f.bytes);
            assert!(!text.contains("Acme - Brand"), "{}", f.name);
            assert!(text.contains("Acme - Kept"), "{}", f.name);
        }
    }

    fn live_with(strategy: &str) -> Live {
        let mut performance = crate::perf::Performance::default();
        performance.campaigns.push(crate::perf::CampaignPerf {
            name: "Acme - Brand".into(),
            bid_strategy: strategy.into(),
            ..Default::default()
        });
        Live {
            baseline: account(),
            performance,
        }
    }

    fn campaign_row(live: Option<&Live>) -> Vec<String> {
        let files = export_csvs(&input(), &account(), live).unwrap();
        let line = file(&files, "bulk/1-campaign.csv")
            .split("\r\n")
            .nth(1)
            .unwrap()
            .to_string();
        line.split(',').map(String::from).collect()
    }

    #[test]
    fn locked_networks_keep_the_bulk_campaign_on_google_search() {
        use crate::perf::{Network, NetworkPerf};
        let mut live = live_with("Manual CPC");
        live.performance.campaigns[0].networks = [Network::SearchPartners, Network::Display]
            .map(|network| NetworkPerf {
                network,
                cost_share_pct: Some(40.0),
                conversions_share_pct: None,
                ctr_pct: None,
            })
            .to_vec();
        let mut input = input();
        input.guardrails.lock_networks = true;
        let files = export_csvs(&input, &account(), Some(&live)).unwrap();
        let sheet = file(&files, "bulk/1-campaign.csv");
        let row = sheet.split("\r\n").nth(1).unwrap();
        assert_eq!(row.split(',').nth(5), Some(SEARCH_NETWORKS), "{row}");
        assert!(
            !sheet.contains("Partners") && !sheet.contains("Display"),
            "{sheet}"
        );
    }

    #[test]
    fn files_are_named_under_the_bulk_folder() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        assert_eq!(files.len(), 5);
        for f in &files {
            assert!(f.name.starts_with("bulk/"), "{}", f.name);
        }
        assert_eq!(BULK_DIR, "bulk");
    }

    #[test]
    fn a_bid_strategy_changed_in_google_ads_is_left_empty() {
        let live = live_with("Maximize conversions");
        let row = campaign_row(Some(&live));
        assert_eq!(row[8], "", "{row:?}");
        let plain = campaign_row(None);
        let mut expected = plain.clone();
        expected[8] = String::new();
        assert_eq!(row, expected, "no other column changes");
    }

    #[test]
    fn manual_cpc_stays_when_live_matches_or_is_absent() {
        assert_eq!(campaign_row(None)[8], "Manual CPC");
        assert_eq!(
            campaign_row(Some(&live_with("Manual CPC")))[8],
            "Manual CPC"
        );
        assert_eq!(
            campaign_row(Some(&live_with("CPC manual")))[8],
            "Manual CPC"
        );
        assert_eq!(
            campaign_row(Some(&live_with("")))[8],
            "Manual CPC",
            "a report without the strategy column says nothing"
        );
    }

    fn ad_lines(files: &[CsvFile]) -> Vec<Vec<String>> {
        let mut rdr =
            csv::Reader::from_reader(file(files, "bulk/5-responsive-search-ads.csv").as_bytes());
        let mut out = vec![rdr.headers().unwrap().iter().map(String::from).collect()];
        out.extend(
            rdr.records()
                .map(|r| r.unwrap().iter().map(String::from).collect::<Vec<_>>()),
        );
        out
    }

    #[test]
    fn without_pins_the_ads_file_keeps_its_28_columns() {
        let files = export_csvs(&input(), &account(), None).unwrap();
        assert_eq!(ad_lines(&files)[0].len(), 28);
    }

    #[test]
    fn a_pin_adds_the_position_columns_after_final_url() {
        let mut a = account();
        a.campaigns[0].ad_groups[0].rsa.headline_pins = vec![Pin {
            text: "h1".into(),
            position: 1,
        }];
        let lines = ad_lines(&export_csvs(&input(), &a, None).unwrap());
        let col = |name: &str| lines[0].iter().position(|c| c == name).unwrap();
        assert!(col("Headline 1 position") > col("Final URL"));
        assert_eq!(lines[1][col("Headline 1 position")], "1");
        assert_eq!(lines[1][col("Headline 2 position")], "");
        assert_eq!(lines[0].len(), 28 + 15 + 4);
    }

    fn replaced_in_live(new_headline: &str) -> (Account, Live) {
        let mut new = account();
        new.campaigns[0].ad_groups[0].rsa.headlines = vec![new_headline.into()];
        let mut performance = crate::perf::Performance::default();
        performance.campaigns.push(crate::perf::CampaignPerf {
            name: "Acme - Brand".into(),
            live_status: Some(crate::perf::LiveStatus::Enabled),
            ..Default::default()
        });
        let live = Live {
            baseline: account(),
            performance,
        };
        (new, live)
    }

    #[test]
    fn a_replaced_ad_with_no_low_texts_adds_one_enabled_row_and_pauses_nothing() {
        let (new, live) = replaced_in_live("Novo");
        let lines = ad_lines(&export_csvs(&input(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 2, "header and the new ad: {lines:?}");
        assert_eq!(&lines[1][..3], ["Ad", "Add", "Enabled"]);
        assert_eq!(lines[1][6], "Novo");
    }

    fn low_h1() -> Vec<crate::perf::AdGroupPerf> {
        vec![crate::perf::AdGroupPerf {
            name: "g1".into(),
            assets: vec![crate::perf::AssetPerf {
                text: "H1".into(),
                kind: "Headline".into(),
                label: crate::perf::AssetLabel::Low,
                label_text: String::new(),
                impressions: 500,
                clicks: 0,
                cost: crate::google::Cents(0),
                conversions: 0.0,
                ctr_pct: None,
                pinned: None,
                status: None,
            }],
            ..Default::default()
        }]
    }

    fn only_on_findings() -> Input {
        let mut input = input();
        input.guardrails.rewrite_only_on_findings = true;
        input
    }

    #[test]
    fn rewrite_only_on_findings_leaves_a_rewrite_with_no_finding_out_of_the_ads_file() {
        let (new, live) = replaced_in_live("Novo");
        let lines = ad_lines(&export_csvs(&only_on_findings(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 1, "only the header: {lines:?}");
    }

    #[test]
    fn rewrite_only_on_findings_still_swaps_an_ad_whose_low_text_ran() {
        let (new, mut live) = replaced_in_live("Novo");
        live.performance.campaigns[0].ad_groups = low_h1();
        let lines = ad_lines(&export_csvs(&only_on_findings(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 3, "header, the new ad, the paused old one");
        assert_eq!(&lines[1][..3], ["Ad", "Add", "Enabled"]);
        assert_eq!(&lines[2][..3], ["Ad", "Edit", "Paused"]);
    }

    #[test]
    fn a_replaced_ad_whose_low_text_ran_adds_a_row_that_pauses_the_old_one() {
        let (new, mut live) = replaced_in_live("Novo");
        live.performance.campaigns[0].ad_groups = low_h1();
        let lines = ad_lines(&export_csvs(&input(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 3, "header, the new ad, the paused old one");
        assert_eq!(&lines[1][..3], ["Ad", "Add", "Enabled"]);
        assert_eq!(&lines[2][..3], ["Ad", "Edit", "Paused"]);
        assert_eq!(
            &lines[2][3..6],
            ["Acme - Brand", "g1", "Responsive search ad"]
        );
        assert_eq!(lines[2][6], "H1", "named by the old headlines");
        assert_eq!(lines[2][27], "https://acme.com/x");
    }

    /// An enabled report ad with one headline, `(impressions, clicks)` of traffic.
    fn serving_ad(id: &str, headline: &str, url: &str, traffic: (u64, u64)) -> crate::perf::AdPerf {
        let mut ad = crate::perf::AdPerf {
            id: id.into(),
            status: Some(crate::perf::LiveStatus::Enabled),
            final_url: url.into(),
            headlines: vec![crate::perf::AdText {
                text: headline.into(),
                pin: Some(1),
            }],
            ..Default::default()
        };
        ad.metrics.impressions = traffic.0;
        ad.metrics.clicks = traffic.1;
        ad
    }

    fn serve_in_g1(live: &mut Live, ads: Vec<crate::perf::AdPerf>) {
        live.performance.campaigns[0].ad_groups = vec![crate::perf::AdGroupPerf {
            name: "g1".into(),
            ads,
            ..Default::default()
        }];
    }

    #[test]
    fn a_trailing_ad_is_paused_by_the_content_the_report_gave_and_the_rewrite_is_added() {
        let (new, mut live) = replaced_in_live("Novo");
        let ads = vec![
            serving_ad("1", "H1", "https://acme.com/x", (1_000, 100)),
            serving_ad("2", "Outro", "https://acme.com/outro", (2_500, 100)),
        ];
        serve_in_g1(&mut live, ads);
        let lines = ad_lines(&export_csvs(&input(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 3, "header, new, trailing one: {lines:?}");
        assert_eq!(&lines[1][..3], ["Ad", "Add", "Enabled"]);
        let other = lines.iter().find(|l| l[6] == "Outro").expect("other ad");
        assert_eq!(&other[..3], ["Ad", "Edit", "Paused"]);
        assert_eq!(other[27], "https://acme.com/outro");
        assert_eq!(lines.iter().filter(|l| l[2] == "Enabled").count(), 1);
    }

    #[test]
    fn a_rewrite_with_no_finding_in_a_group_serving_three_ads_has_no_ad_row() {
        let (new, mut live) = replaced_in_live("Novo");
        let ads = vec![
            serving_ad("1", "H1", "https://acme.com/x", (1_000, 10)),
            serving_ad("2", "Dois", "https://acme.com/dois", (1_000, 10)),
            serving_ad("3", "Tres", "https://acme.com/tres", (1_000, 10)),
        ];
        serve_in_g1(&mut live, ads);
        let lines = ad_lines(&export_csvs(&input(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 1, "only the header: {lines:?}");
    }

    #[test]
    fn an_ad_that_did_not_change_adds_no_pause_row() {
        let (new, live) = replaced_in_live("H1");
        let lines = ad_lines(&export_csvs(&input(), &new, Some(&live)).unwrap());
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn a_plan_keyword_paused_in_the_report_is_not_written_enabled() {
        use crate::perf::{
            AdGroupPerf, KeywordPerf, LiveStatus, ReportFile, ReportKind, ReportedMatch,
        };
        let (new, mut live) = replaced_in_live("H1");
        let keyword = |status| KeywordPerf {
            not_serving: false,
            text: "acme".into(),
            match_type: Some(ReportedMatch::Phrase),
            live_status: Some(status),
            status_reasons: String::new(),
            signals: vec![],
            max_cpc: None,
            quality_score: None,
            first_page_bid: None,
            top_of_page_bid: None,
            metrics: Default::default(),
        };
        let mut status_of = |status| {
            live.performance.reports = vec![ReportFile {
                file: "keywords.csv".into(),
                kind: ReportKind::Keywords,
                rows: 1,
                window: None,
            }];
            live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
                name: "g1".into(),
                keywords: vec![keyword(status)],
                ..Default::default()
            }];
            let files = export_csvs(&input(), &new, Some(&live)).unwrap();
            let mut rdr = csv::Reader::from_reader(file(&files, "bulk/3-keywords.csv").as_bytes());
            let rows: Vec<Vec<String>> = rdr
                .records()
                .map(|r| r.unwrap().iter().map(String::from).collect())
                .collect();
            assert_eq!(rows.len(), 1);
            rows[0][2].clone()
        };
        assert_eq!(status_of(LiveStatus::Paused), "Paused");
        assert_eq!(status_of(LiveStatus::Enabled), "Enabled");
    }

    #[test]
    fn a_plan_keyword_the_report_never_lists_is_not_written_to_the_bulk_file() {
        use crate::perf::{
            AdGroupPerf, KeywordPerf, LiveStatus, ReportFile, ReportKind, ReportedMatch,
        };
        let (new, mut live) = replaced_in_live("H1");
        let keyword = |text: &str| KeywordPerf {
            text: text.into(),
            match_type: Some(ReportedMatch::Phrase),
            live_status: Some(LiveStatus::Enabled),
            status_reasons: String::new(),
            signals: vec![],
            max_cpc: None,
            quality_score: None,
            first_page_bid: None,
            top_of_page_bid: None,
            not_serving: false,
            metrics: Default::default(),
        };
        live.performance.reports = vec![ReportFile {
            file: "keywords.csv".into(),
            kind: ReportKind::Keywords,
            rows: 1,
            window: None,
        }];
        live.performance.campaigns[0].ad_groups = vec![AdGroupPerf {
            name: "g1".into(),
            keywords: vec![keyword("other")],
            ..Default::default()
        }];
        let rows = |live: &Live| {
            let files = export_csvs(&input(), &new, Some(live)).unwrap();
            let mut rdr = csv::Reader::from_reader(file(&files, "bulk/3-keywords.csv").as_bytes());
            rdr.records().count()
        };
        assert_eq!(rows(&live), 0, "acme was exported and never imported");
        live.performance.reports.clear();
        assert_eq!(rows(&live), 1, "no keywords report, nothing is left out");
    }
}
