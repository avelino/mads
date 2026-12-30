//! The report sections of a `mads generate --alongside` run and of its later optimize runs: the
//! searches of the new products before and after, the checklist before enabling, and the
//! negatives suggested for the live campaigns. Report only: nothing here reaches a file or an
//! agent.

use std::fmt::Write as _;

use crate::{
    gaps::cell,
    perf::{Demand, Live, Metrics, Performance, ProductDemand, ReportKind, Window},
};

/// Clicks a day must grow, or fall, this much or more, in percent, before the reading says the
/// searches changed: a smaller change is inside what two periods of the same searches show anyway.
const GROWTH_PCT: u64 = 10;

pub(crate) fn sections(md: &mut String, live: &Live, comma: bool) {
    let p = &live.performance;
    if !p.alongside {
        return;
    }
    demand(md, p, comma);
    if p.missing_reports.contains(&ReportKind::Keywords) {
        md.push_str("No keywords report: E52 could not check the keywords of the live campaigns, so a new keyword may repeat one that already serves there. Export the keywords report with the others next time.\n\n");
    }
    if p.plan_fixed {
        checklist(md);
        live_negatives(md, p);
    }
}

fn demand(md: &mut String, p: &Performance, comma: bool) {
    match (&p.demand_before, &p.demand_now) {
        (Some(before), Some(now)) => compared(md, before, now, comma),
        (Some(before), None) if p.plan_fixed => baseline(md, before, comma),
        (Some(before), None) => {
            let _ = writeln!(
                md,
                "## Searches of the new products, before and now\n\nThe reports of this run have no search terms report, so there is nothing to compare with the baseline of {}. Export it with the others to see whether the new campaigns added demand.\n",
                period(&before.window)
            );
        }
        (None, _) if p.plan_fixed => md.push_str(
            "## Searches of the new products before this run\n\nThe reports had no search terms report: there is no baseline of the products' searches, so a later `mads optimize` cannot tell whether the new campaigns added demand or moved it from the live ones.\n\n",
        ),
        (None, _) => {}
    }
}

fn period(w: &Option<Window>) -> String {
    match w {
        Some(w) => format!("{} to {} ({} days)", w.start, w.end, w.days),
        None => "a period the reports do not state".to_string(),
    }
}

fn amount(x: f64, comma: bool) -> String {
    let s = format!("{x:.2}");
    if comma { s.replace('.', ",") } else { s }
}

/// Conversions with no decimals when they are whole.
fn count(x: f64, comma: bool) -> String {
    if x.fract() == 0.0 {
        format!("{x:.0}")
    } else {
        amount(x, comma)
    }
}

fn ctr(m: &Metrics, comma: bool) -> String {
    m.ctr_pct.map_or("-".to_string(), |c| {
        let s = format!("{c}%");
        if comma { s.replace('.', ",") } else { s }
    })
}

/// Bold Markdown text: `cell` escapes, and a `*` would end the bold.
fn bold(text: &str) -> String {
    format!("**{}**", cell(text).replace('*', "\\*"))
}

/// The first run: the searches of each product before the new campaigns exist.
fn baseline(md: &mut String, before: &Demand, comma: bool) {
    let _ = writeln!(
        md,
        "## Searches of the new products before this run\n\nEvery search of each approved product in every campaign of the account, from {}, before the new campaigns run. A later `mads optimize` of this run compares the same searches with it, so you see whether the new campaigns added demand or only moved it from the live ones.\n",
        period(&before.window)
    );
    if before.mixed_windows {
        md.push_str("The reports cover different dates: export them again for the same dates before you compare.\n\n");
    }
    md.push_str("| Product | Clicks | Impressions | CTR | Cost | Conversions |\n|---|---:|---:|---:|---:|---:|\n");
    for p in &before.products {
        let m = &p.all;
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} |",
            cell(&p.name),
            m.clicks,
            m.impressions,
            ctr(m, comma),
            amount(m.cost, comma),
            count(m.conversions, comma)
        );
    }
    md.push('\n');
}

/// The days of both periods when both are known: then clicks compare a day. Otherwise the
/// periods cannot be compared and the clicks are shown in total.
fn both_days(before: &Option<Window>, now: &Option<Window>) -> Option<(u32, u32)> {
    match (before, now) {
        (Some(b), Some(n)) if b.days > 0 && n.days > 0 => Some((b.days, n.days)),
        _ => None,
    }
}

/// A later optimize: the same searches in the new period, in every campaign and in the new ones.
fn compared(md: &mut String, before: &Demand, now: &Demand, comma: bool) {
    let days = both_days(&before.window, &now.window);
    let unit = if days.is_some() {
        "clicks a day"
    } else {
        "clicks"
    };
    let _ = writeln!(
        md,
        "## Searches of the new products, before and now\n\nBefore: {}. Now: {}. Every campaign of the account counts, so the new campaigns added demand when the clicks of their searches grew by {GROWTH_PCT}% or more a day, added none when they fell by {GROWTH_PCT}% or more, and moved it from the live campaigns in between. Clicks also move with season, bids and ad position, so a reading is a hint, not proof.\n",
        period(&before.window),
        period(&now.window)
    );
    if before.mixed_windows || now.mixed_windows {
        md.push_str("Some reports cover different dates: export them again for the same dates before you compare.\n\n");
    }
    let _ = writeln!(
        md,
        "| Product | Before, {unit} | Now, {unit} | Now in the new campaigns, clicks | Now in the live campaigns, clicks | Cost before | Cost now | Conversions before | Conversions now | Reading |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---|"
    );
    for p in &before.products {
        if let Some(n) = now.product(&p.id) {
            compared_row(md, p, n, days, comma);
        }
    }
    md.push('\n');
}

fn compared_row(
    md: &mut String,
    before: &ProductDemand,
    now: &ProductDemand,
    days: Option<(u32, u32)>,
    comma: bool,
) {
    let (was, is) = match days {
        Some((b, n)) => (
            amount(before.all.clicks as f64 / f64::from(b), comma),
            amount(now.all.clicks as f64 / f64::from(n), comma),
        ),
        None => (before.all.clicks.to_string(), now.all.clicks.to_string()),
    };
    let reading = match days {
        None => "cannot compare: the reports do not state their period".to_string(),
        Some(d) => reading(before, now, d, comma),
    };
    let _ = writeln!(
        md,
        "| {} | {was} | {is} | {} | {} | {} | {} | {} | {} | {reading} |",
        cell(&before.name),
        now.run.clicks,
        now.all.clicks.saturating_sub(now.run.clicks),
        amount(before.all.cost, comma),
        amount(now.all.cost, comma),
        count(before.all.conversions, comma),
        count(now.all.conversions, comma)
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trend {
    Grew,
    Fell,
    Flat,
}

/// How the clicks a day moved, in whole numbers: `now / now_days` against `before / before_days`
/// becomes `now * before_days * 100` against `before * now_days * (100 ± GROWTH_PCT)`, so exactly
/// `GROWTH_PCT` up or down is a change. From zero clicks, any click is growth.
fn trend(before: u64, before_days: u32, now: u64, now_days: u32) -> Trend {
    let is = u128::from(now) * u128::from(before_days) * 100;
    let was = u128::from(before) * u128::from(now_days);
    let pct = u128::from(GROWTH_PCT);
    if is > was * 100 && is >= was * (100 + pct) {
        Trend::Grew
    } else if is < was * 100 && is <= was * (100 - pct) {
        Trend::Fell
    } else {
        Trend::Flat
    }
}

/// What the clicks of one product's searches say over the two periods (`days`: before, now).
fn reading(before: &ProductDemand, now: &ProductDemand, days: (u32, u32), comma: bool) -> String {
    let a_day = |clicks: u64, d: u32| clicks as f64 / f64::from(d);
    let (was, is) = (
        a_day(before.all.clicks, days.0),
        a_day(now.all.clicks, days.1),
    );
    if now.run.clicks == 0 {
        return "no click yet in the new campaigns".to_string();
    }
    match trend(before.all.clicks, days.0, now.all.clicks, days.1) {
        Trend::Grew => format!("added demand: {} more clicks a day", amount(is - was, comma)),
        Trend::Fell => format!(
            "fewer searches: {} fewer clicks a day across the account, so the new campaigns added no demand",
            amount(was - is, comma)
        ),
        Trend::Flat => "moved demand: the searches stayed about the same, and the new campaigns took clicks the live ones had".to_string(),
    }
}

fn checklist(md: &mut String) {
    md.push_str(
        "## Before enabling the new campaigns\n\n\
         Check these in Google Ads before you enable them, so the new campaigns compete on the same terms as the live ones and their numbers compare:\n\n\
         - Conversion goals: the same as the live campaigns (campaign settings, Goals), so both count the same actions.\n\
         - Locations, languages and networks: the same as the live campaigns that served these searches, with Search partners and the Display Network on or off the same way.\n\
         - AI Max for Search campaigns: off, so the keywords of this run decide which searches the new campaigns get.\n\
         - Judge them only after 14 days or 2 to 3 conversion cycles (the time from a click to its conversion), whichever is longer: earlier numbers are noise.\n\n",
    );
}

/// The `live_negative` of `gaps.toml` for the approved products. Never exported.
fn live_negatives(md: &mut String, p: &Performance) {
    if p.live_negatives.is_empty() {
        return;
    }
    md.push_str(
        "## Negatives suggested for the live campaigns\n\n\
         No file has them: this run never writes a row for a live campaign. Once the new campaigns have run a few days and serve these searches, add each one by hand as an exact negative of its live campaign, so one search is not served by two campaigns:\n\n",
    );
    for n in &p.live_negatives {
        let _ = writeln!(md, "- {}", bold(&n.campaign));
        for k in &n.keywords {
            let _ = writeln!(md, "  - [{}]", cell(k));
        }
    }
    md.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gaps::LiveNegative,
        google::Account,
        perf::{Demand, Metrics, ProductDemand, Window},
    };

    fn metrics(clicks: u64, impressions: u64, cost: f64, conversions: f64) -> Metrics {
        let mut m = Metrics {
            clicks,
            impressions,
            cost,
            conversions,
            ..Default::default()
        };
        m.derive();
        m
    }

    fn window(start: &str, end: &str, days: u32) -> Option<Window> {
        Some(Window {
            start: start.into(),
            end: end.into(),
            days,
        })
    }

    fn demand(w: Option<Window>, rows: &[(&str, Metrics, Metrics)]) -> Demand {
        Demand {
            window: w,
            mixed_windows: false,
            products: rows
                .iter()
                .map(|(name, all, run)| ProductDemand {
                    id: crate::input::slugify(name),
                    name: (*name).into(),
                    all: all.clone(),
                    run: run.clone(),
                })
                .collect(),
        }
    }

    fn first_run() -> Live {
        Live {
            baseline: Account::default(),
            performance: Performance {
                alongside: true,
                plan_fixed: true,
                demand_before: Some(demand(
                    window("2026-10-03", "2026-10-30", 28),
                    &[(
                        "Alamos Malbec",
                        metrics(47, 1000, 23.0, 2.0),
                        Metrics::default(),
                    )],
                )),
                live_negatives: vec![LiveNegative {
                    campaign: "Vinellu - Marca".into(),
                    keywords: vec!["alamos malbec".into(), "alamos malbec preço".into()],
                }],
                ..Default::default()
            },
        }
    }

    fn render(live: &Live) -> String {
        let mut md = String::new();
        sections(&mut md, live, true);
        md
    }

    #[test]
    fn nothing_without_the_mode() {
        let mut live = first_run();
        live.performance.alongside = false;
        assert_eq!(render(&live), "");
    }

    #[test]
    fn the_first_run_shows_the_baseline_the_checklist_and_the_live_negatives() {
        let md = render(&first_run());
        for needle in [
            "## Searches of the new products before this run",
            "from 2026-10-03 to 2026-10-30 (28 days)",
            "every campaign of the account",
            "| Alamos Malbec | 47 | 1000 | 4,7% | 23,00 | 2 |",
            "mads optimize",
            "## Before enabling the new campaigns",
            "Conversion goals",
            "same as the live campaigns",
            "Locations, languages and networks",
            "AI Max",
            "off",
            "14 days",
            "2 to 3 conversion cycles",
            "## Negatives suggested for the live campaigns",
            "No file has them",
            "a few days",
            "- **Vinellu - Marca**\n  - [alamos malbec]\n  - [alamos malbec preço]\n",
        ] {
            assert!(md.contains(needle), "{needle}\n{md}");
        }
    }

    #[test]
    fn the_first_run_without_search_terms_says_there_is_no_baseline() {
        let mut live = first_run();
        live.performance.demand_before = None;
        live.performance.live_negatives.clear();
        let md = render(&live);
        assert!(md.contains("no baseline"), "{md}");
        assert!(md.contains("## Before enabling the new campaigns"), "{md}");
        assert!(!md.contains("## Negatives suggested"), "{md}");
    }

    /// Alamos grew from 28 to 42 clicks a day over half the days; Cartuxa stayed at 1 a day while
    /// the new campaign took half of it; Luigi got no click in the new campaign.
    fn later_run() -> Live {
        let mut live = first_run();
        let p = &mut live.performance;
        p.plan_fixed = false;
        p.live_negatives.clear();
        p.demand_before = Some(demand(
            window("2026-10-03", "2026-10-30", 28),
            &[
                (
                    "Alamos Malbec",
                    metrics(56, 1000, 23.0, 2.0),
                    Metrics::default(),
                ),
                ("Cartuxa", metrics(28, 400, 10.0, 1.0), Metrics::default()),
                (
                    "Luigi Bosca",
                    metrics(14, 300, 5.0, 0.0),
                    Metrics::default(),
                ),
            ],
        ));
        p.demand_now = Some(demand(
            window("2026-11-01", "2026-11-14", 14),
            &[
                (
                    "Alamos Malbec",
                    metrics(42, 800, 20.0, 3.0),
                    metrics(20, 300, 9.0, 2.0),
                ),
                (
                    "Cartuxa",
                    metrics(14, 200, 6.0, 1.0),
                    metrics(7, 90, 3.0, 1.0),
                ),
                ("Luigi Bosca", metrics(7, 150, 2.0, 0.0), Metrics::default()),
            ],
        ));
        live
    }

    #[test]
    fn a_later_run_compares_the_searches_with_the_baseline() {
        let md = render(&later_run());
        for needle in [
            "## Searches of the new products, before and now",
            "Before: 2026-10-03 to 2026-10-30 (28 days). Now: 2026-11-01 to 2026-11-14 (14 days).",
            "clicks a day",
            "| Alamos Malbec | 2,00 | 3,00 | 20 | 22 |",
            "added demand: 1,00 more clicks a day",
            "| Cartuxa | 1,00 | 1,00 | 7 | 7 |",
            "moved demand",
            "| Luigi Bosca | 0,50 | 0,50 | 0 | 7 |",
            "no click yet",
        ] {
            assert!(md.contains(needle), "{needle}\n{md}");
        }
        assert!(!md.contains("## Before enabling"), "{md}");
        assert!(!md.contains("## Negatives suggested"), "{md}");
    }

    /// The readings need both periods: one unknown on either side, or both, means no reading.
    #[test]
    fn a_reading_needs_both_periods() {
        let known = later_run();
        let p = &known.performance;
        let (before_w, now_w) = (
            p.demand_before.as_ref().unwrap().window.clone(),
            p.demand_now.as_ref().unwrap().window.clone(),
        );
        for (before, now) in [
            (before_w.clone(), None),
            (None, now_w.clone()),
            (None, None),
        ] {
            let mut live = later_run();
            let p = &mut live.performance;
            p.demand_before.as_mut().unwrap().window = before.clone();
            p.demand_now.as_mut().unwrap().window = now.clone();
            let md = render(&live);
            let rows: Vec<&str> = md.lines().filter(|l| l.starts_with("| Cartuxa")).collect();
            assert_eq!(rows.len(), 1, "{md}");
            assert!(
                rows[0].contains("| 28 | 14 |")
                    && rows[0].contains("cannot compare: the reports do not state their period"),
                "{before:?} {now:?}: {md}"
            );
            assert!(
                !md.contains("added demand:") && !md.contains("moved demand:"),
                "{md}"
            );
            assert!(!md.contains("clicks a day"), "totals, not a day: {md}");
        }
    }

    #[test]
    fn the_reading_is_a_hint_and_says_when_the_searches_fell() {
        let mut live = later_run();
        let p = &mut live.performance;
        p.demand_before
            .as_mut()
            .unwrap()
            .products
            .push(ProductDemand {
                id: "rose-tinto".into(),
                name: "Rosé | Tinto".into(),
                all: metrics(28, 400, 10.0, 1.0),
                run: Metrics::default(),
            });
        p.demand_now.as_mut().unwrap().products.push(ProductDemand {
            id: "rose-tinto".into(),
            name: "Rosé | Tinto".into(),
            all: metrics(7, 100, 2.0, 0.0),
            run: metrics(3, 40, 1.0, 0.0),
        });
        let md = render(&live);
        assert!(
            md.contains("season, bids and ad position") && md.contains("a hint, not proof"),
            "{md}"
        );
        let row = md
            .lines()
            .find(|l| l.starts_with("| Rosé \\| Tinto |"))
            .unwrap_or_else(|| panic!("the name is escaped: {md}"));
        assert!(
            row.contains("fewer searches: 0,50 fewer clicks a day"),
            "{row}"
        );
        assert!(!row.contains("took clicks"), "{row}");
    }

    #[test]
    fn a_later_run_without_search_terms_has_nothing_to_compare() {
        let mut live = later_run();
        live.performance.demand_now = None;
        let md = render(&live);
        assert!(
            md.contains("## Searches of the new products, before and now"),
            "{md}"
        );
        assert!(md.contains("nothing to compare"), "{md}");
        assert!(!md.contains("before this run"), "{md}");
        assert!(!md.contains("| Alamos Malbec |"), "{md}");
    }

    #[test]
    fn names_are_escaped_in_tables_and_bold_text() {
        let mut live = first_run();
        let p = &mut live.performance;
        p.demand_before.as_mut().unwrap().products[0].name = "Alamos | Malbec".into();
        p.live_negatives[0].campaign = "Marca *Top* | A".into();
        let md = render(&live);
        assert!(md.contains("| Alamos \\| Malbec | 47 |"), "{md}");
        assert!(
            md.contains("- **Marca \\*Top\\* \\| A**\n  - [alamos malbec]\n"),
            "{md}"
        );
    }

    #[test]
    fn without_a_keywords_report_the_report_says_e52_did_not_check() {
        for plan_fixed in [true, false] {
            let mut live = if plan_fixed { first_run() } else { later_run() };
            let md = render(&live);
            assert!(!md.contains("E52 could not check"), "{md}");
            live.performance.missing_reports = vec![crate::perf::ReportKind::Keywords];
            let md = render(&live);
            assert!(
                md.contains(
                    "No keywords report: E52 could not check the keywords of the live campaigns"
                ),
                "{md}"
            );
        }
    }

    /// Exactly 10% up or down reads as a change, a click less does not, in whole numbers.
    #[test]
    fn the_trend_at_the_ten_percent_boundary() {
        // (before clicks, before days, now clicks, now days, expected)
        let cases = [
            (280, 28, 308, 28, Trend::Grew),
            (280, 28, 307, 28, Trend::Flat),
            (280, 28, 252, 28, Trend::Fell),
            (280, 28, 253, 28, Trend::Flat),
            // 28.0 to 30.8 a day: exactly +10%, which floats miss.
            (280, 10, 154, 5, Trend::Grew),
            (280, 10, 126, 5, Trend::Fell),
            (0, 28, 5, 14, Trend::Grew),
            (0, 28, 0, 14, Trend::Flat),
            (5, 28, 0, 14, Trend::Fell),
            (u64::MAX, 1, u64::MAX, 1, Trend::Flat),
        ];
        for (bc, bd, nc, nd, expected) in cases {
            assert_eq!(trend(bc, bd, nc, nd), expected, "{bc}/{bd} to {nc}/{nd}");
        }
    }

    /// Unknown periods give total clicks, whole like the other click columns; known periods give
    /// clicks a day with two decimals.
    #[test]
    fn total_clicks_are_whole_and_clicks_a_day_have_decimals() {
        let mut live = later_run();
        live.performance.demand_now.as_mut().unwrap().window = None;
        let md = render(&live);
        assert!(md.contains("| Alamos Malbec | 56 | 42 | 20 | 22 |"), "{md}");
        assert!(!md.contains("56,00"), "{md}");
        let md = render(&later_run());
        assert!(
            md.contains("| Alamos Malbec | 2,00 | 3,00 | 20 | 22 |"),
            "{md}"
        );
    }

    /// One negative a line under its campaign, each escaped like the campaign names.
    #[test]
    fn live_negatives_are_one_a_line_under_their_campaign() {
        let mut live = first_run();
        live.performance.live_negatives.push(LiveNegative {
            campaign: "Vinellu - Vinhos".into(),
            keywords: vec!["cartuxa | tinto".into()],
        });
        let md = render(&live);
        assert!(
            md.contains(
                "- **Vinellu - Marca**\n  - [alamos malbec]\n  - [alamos malbec preço]\n- **Vinellu - Vinhos**\n  - [cartuxa \\| tinto]\n"
            ),
            "{md}"
        );
        assert!(!md.contains("], ["), "{md}");
    }
}
