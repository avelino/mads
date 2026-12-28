use std::{collections::BTreeMap, fmt::Write};

use crate::{
    events::Totals,
    google::{
        Account, AdGroup, BULK_DIR, CampaignKind, EDITOR_FILE, ExportLayout, Issue, PAUSE_FILE,
        ProductScope, folder_name, product_share,
    },
    images::ImageStepResult,
    input::{ExportStatus, Input},
    perf::Live,
    post::UrlResult,
    workspace::{MissionState, MissionStatus},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatus {
    Success,
    /// Validation or URL check errors: nothing was exported.
    Invalid,
    /// Some missions failed: `--resume` retries them.
    Incomplete,
}

pub struct ReportData {
    pub run_id: String,
    pub date: String,
    pub provider: String,
    pub model: Option<String>,
    pub input: Input,
    pub account: Account,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    pub notes: Vec<String>,
    /// `None` when the URL check was skipped or did not run.
    pub urls: Option<Vec<UrlResult>>,
    pub missions: BTreeMap<String, MissionState>,
    pub totals: Totals,
    pub status: ReportStatus,
    /// What the image step did. Default when the run has no image campaign.
    pub images: ImageStepResult,
    /// Set by `mads optimize`: the account that ran and its reports.
    pub live: Option<Live>,
    /// Which CSV set this run wrote.
    pub layout: ExportLayout,
    /// The `--max-tokens` of this run. 0 means unlimited or unknown: no budget note.
    pub max_tokens: u64,
}

const EXAMPLES_PER_CODE: usize = 5;

pub fn render_report(d: &ReportData) -> String {
    let mut md = String::new();
    if d.layout == ExportLayout::Bulk && matches!(d.status, ReportStatus::Success) {
        let _ = write!(
            md,
            "> Import only `google-ads/{EDITOR_FILE}` into Google Ads Editor. Do not import the web bulk CSVs (`google-ads/{BULK_DIR}/`) into Editor."
        );
        if has_deferred_pauses(d) {
            let _ = write!(
                md,
                " Import `google-ads/{PAUSE_FILE}` later, as the last step of How to import says."
            );
        }
        md.push_str("\n\n");
    }
    let model = d.model.as_deref().unwrap_or("default");
    let _ = writeln!(md, "# mads report: {}", d.input.business.name);
    let _ = writeln!(
        md,
        "{} | {} | provider {} | model {}\n",
        d.run_id, d.date, d.provider, model
    );
    md.push_str(status_line(d));
    md.push_str("\n\n");
    summary(&mut md, d);
    if let Some(live) = &d.live {
        crate::report_live::performance(&mut md, live);
        crate::report_alongside::sections(&mut md, live, d.input.export.decimal_comma);
    }
    bids(&mut md, d);
    strategy(&mut md, d);
    if let Some(live) = &d.live {
        let comma = d.input.export.decimal_comma;
        let deferred = d.layout == ExportLayout::Bulk;
        crate::report_live::changes_in(
            &mut md,
            live,
            &d.account,
            comma,
            &d.input.guardrails,
            deferred,
        );
    }
    ad_pins(&mut md, d);
    validation(&mut md, d);
    url_check(&mut md, d);
    restricted(&mut md, d);
    images(&mut md, d);
    no_logo_note(&mut md, d);
    usage(&mut md, d);
    import_steps(&mut md, d);
    after_launch(&mut md, d);
    md
}

/// Groups with no pins are listed one per line up to this many, then in a single line.
const NO_PINS_INLINE: usize = 3;

/// The Ad pins section: the pins of every Search ad the files write, held rewrites left out.
fn ad_pins(md: &mut String, d: &ReportData) {
    let held = match &d.live {
        Some(live) if d.layout == ExportLayout::Bulk => {
            crate::google::held_ads(live, &d.input.guardrails, &d.account)
        }
        _ => Vec::new(),
    };
    ad_pins_section(md, &d.account, &held);
}

/// `held` holds normalized (campaign, group) names whose new ad no file carries.
pub(crate) fn ad_pins_section(md: &mut String, account: &Account, held: &[(String, String)]) {
    let mut pinned = Vec::new();
    let mut plain = Vec::new();
    let searches = account
        .campaigns
        .iter()
        .filter(|c| c.kind == CampaignKind::Search);
    for c in searches {
        let campaign = crate::google::normalize(&c.name);
        for g in &c.ad_groups {
            if held.contains(&(campaign.clone(), crate::google::normalize(&g.name))) {
                continue;
            }
            match pin_line(g) {
                Some(line) => pinned.push(format!("- {}: {line}", g.name)),
                None => plain.push(g.name.as_str()),
            }
        }
    }
    if pinned.is_empty() && plain.is_empty() {
        return;
    }
    md.push_str(
        "## Ad pins\n\nGoogle shows a pinned text only at its position. Other texts rotate.\n\n",
    );
    for line in &pinned {
        let _ = writeln!(md, "{line}");
    }
    if plain.len() > NO_PINS_INLINE {
        let _ = writeln!(md, "- No pins: {}", plain.join(", "));
    } else {
        for name in plain {
            let _ = writeln!(md, "- {name}: no pins");
        }
    }
    md.push('\n');
}

fn pin_line(g: &AdGroup) -> Option<String> {
    let headlines = g.rsa.headline_pins.iter().map(|p| ("headline", p));
    let descriptions = g.rsa.description_pins.iter().map(|p| ("description", p));
    let parts: Vec<String> = headlines
        .chain(descriptions)
        .map(|(kind, p)| format!("{kind} \"{}\" at {}", p.text, p.position))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What to expect from Google's restricted content review, and the exception request to paste.
fn restricted(md: &mut String, d: &ReportData) {
    let b = &d.input.business;
    if b.restricted.is_empty() {
        return;
    }
    let policies: Vec<&str> = b.restricted.iter().map(|r| r.policy()).collect();
    let policy = policies.join(", ");
    let about = b
        .description
        .split(". ")
        .next()
        .unwrap_or(&b.description)
        .trim_end_matches('.');
    let _ = writeln!(
        md,
        "## Restricted categories\n\n\
         `business.toml` lists this business under Google Ads restricted content: {policy}. \
         Google may refuse some keywords and ads at upload even when they only inform, often by product name. \
         In Google Ads Editor they show an error such as `Alcohol sale` after posting.\n\n\
         If the business does not do what the policy restricts (for example, it does not sell the product online), \
         select the refused items in Editor, tick Request exception, paste the text below, and post again. \
         Google reviews it in a few business days. Otherwise remove the items.\n\n\
         > {name} ({url}): {about}. Our ads and keywords give information, reviews and comparisons about products in the {policy} category. We do not sell these products online. Please review them under the {policy} policy.\n",
        name = b.name,
        url = b.url,
    );
}

fn has_images(d: &ReportData) -> bool {
    d.account.campaigns.iter().any(|c| c.kind.has_images())
}

/// Without a logo Demand Gen and Performance Max cannot be planned: say so once.
fn no_logo_note(md: &mut String, d: &ReportData) {
    let planned = d.account.campaigns.iter().any(|c| {
        matches!(
            c.kind,
            CampaignKind::DemandGen | CampaignKind::PerformanceMax
        )
    });
    if d.input.logo.is_none() && !planned {
        md.push_str("## Image campaigns\n\nImage campaigns were not planned: `business.toml` has no `[brand] logo`.\n\n");
    }
}

fn images(md: &mut String, d: &ReportData) {
    if !has_images(d) {
        return;
    }
    let model = d.images.model.as_deref().unwrap_or("none");
    let attach = if d.layout == ExportLayout::DriveFolders {
        "The package copies each file to its `Images/` folder and `setupImageCampaigns` attaches it, see How to import."
    } else {
        "Attach each file to its ad or asset group in Google Ads Editor, see How to import."
    };
    let _ = writeln!(
        md,
        "## Images\n\nModel {model}: {} generated in this run, {} reused. {attach}\n",
        d.images.generated, d.images.reused
    );
    md.push_str("| Campaign | Asset group | Image | Ratio | Reference | File |\n|---|---|---|---|---|---|\n");
    for c in d.account.campaigns.iter().filter(|c| c.kind.has_images()) {
        for g in &c.asset_groups {
            for b in &g.images {
                let file = b
                    .file
                    .as_deref()
                    .map_or("missing".to_string(), |f| format!("`editor/{f}`"));
                let reference = b.reference.as_deref().unwrap_or("");
                let _ = writeln!(
                    md,
                    "| {} | {} | {} | {:?} | {reference} | {file} |",
                    c.name, g.name, b.id, b.ratio
                );
            }
        }
    }
    if d.input.logo.is_some()
        && d.account.campaigns.iter().any(|c| {
            matches!(
                c.kind,
                CampaignKind::DemandGen | CampaignKind::PerformanceMax
            )
        })
    {
        md.push_str("\nDemand Gen ads and Performance Max asset groups also take the logo: `editor/images/logo.png`.\n");
    }
    md.push('\n');
}

fn status_line(d: &ReportData) -> &'static str {
    match d.status {
        ReportStatus::Success => {
            "> Ready to import. Review the files in `google-ads/` before uploading."
        }
        ReportStatus::Invalid => {
            "> Not exported: the account has errors. Fix them and run `mads export <run-dir>`, or generate again."
        }
        ReportStatus::Incomplete => {
            "> Incomplete: some missions failed. Run `mads generate --resume <run-dir>` to retry only those."
        }
    }
}

fn summary(md: &mut String, d: &ReportData) {
    let (comma, cur) = (d.input.export.decimal_comma, &d.input.budget.currency);
    md.push_str("## Summary\n\n| Campaign | Format | Intent | Daily budget | Bidding | Groups | Keywords |\n|---|---|---|---|---|---|---|\n");
    for c in &d.account.campaigns {
        let kws: usize = c.ad_groups.iter().map(|g| g.keywords.len()).sum();
        let intent = serde_json::to_value(c.intent)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} {} | {} | {} | {} |",
            c.name,
            c.kind.label(),
            intent,
            c.daily_budget.format_cpc(comma),
            cur,
            c.bid_strategy.label(),
            c.ad_groups.len() + c.asset_groups.len(),
            kws
        );
    }
    md.push('\n');
}

fn bids(md: &mut String, d: &ReportData) {
    let comma = d.input.export.decimal_comma;
    md.push_str("## Budget and bids\n\nBudget shares and CPCs are estimates. mads has no auction data, so check them against the Keyword Planner before turning campaigns on.\n\n");
    for c in &d.account.campaigns {
        let _ = writeln!(md, "**{}**: {}\n", c.name, c.rationale);
        for g in &c.ad_groups {
            let _ = writeln!(
                md,
                "- {}: CPC {} ({})",
                g.name,
                g.default_cpc.format_cpc(comma),
                g.cpc_rationale
            );
        }
        md.push('\n');
    }
}

/// The strategy the run followed and the budget share its product campaigns got.
fn strategy(md: &mut String, d: &ReportData) {
    let Some(s) = &d.input.strategy else {
        return;
    };
    let _ = writeln!(
        md,
        "## Strategy\n\n**{}**, intent {}.\n\nProducts:\n",
        s.name,
        s.intent.as_str()
    );
    for url in &s.products {
        let _ = writeln!(md, "- {url}");
    }
    let (product, base) = product_share(&d.account, &ProductScope::new(&d.input));
    let share = (product * 100).checked_div(base).unwrap_or(0);
    let _ = writeln!(
        md,
        "\nProduct campaigns got {share}% of the non-brand budget (asked for at least {}%).\n",
        s.min_share
    );
}

fn validation(md: &mut String, d: &ReportData) {
    md.push_str("## Validation\n\n");
    if d.errors.is_empty() && d.warnings.is_empty() && d.notes.is_empty() {
        md.push_str("No errors and no warnings.\n\n");
        return;
    }
    group(md, "Errors", &d.errors);
    group(md, "Warnings", &d.warnings);
    if !d.notes.is_empty() {
        md.push_str("### Notes\n\n");
        d.notes.iter().for_each(|n| {
            let _ = writeln!(md, "- {n}");
        });
        md.push('\n');
    }
}

fn group(md: &mut String, title: &str, issues: &[Issue]) {
    if issues.is_empty() {
        return;
    }
    let _ = writeln!(md, "### {title}\n");
    let mut by_code: BTreeMap<&str, Vec<&Issue>> = BTreeMap::new();
    issues
        .iter()
        .for_each(|i| by_code.entry(i.code.as_str()).or_default().push(i));
    for (code, list) in by_code {
        let _ = writeln!(md, "**{code} ({})**\n", list.len());
        for i in list.iter().take(EXAMPLES_PER_CODE) {
            let _ = writeln!(md, "- `{}`: {}", i.path, i.message);
        }
        if list.len() > EXAMPLES_PER_CODE {
            let _ = writeln!(md, "- and {} more", list.len() - EXAMPLES_PER_CODE);
        }
        md.push('\n');
    }
}

fn url_check(md: &mut String, d: &ReportData) {
    md.push_str("## URL check\n\n");
    let Some(urls) = &d.urls else {
        md.push_str("skipped\n\n");
        return;
    };
    md.push_str("| URL | Status |\n|---|---|\n");
    for u in urls {
        let status = u
            .status
            .map_or("unreachable".to_string(), |s| s.to_string());
        let _ = writeln!(md, "| {} | {} |", u.url, status);
    }
    md.push('\n');
}

fn usage(md: &mut String, d: &ReportData) {
    md.push_str("## Usage\n\n| Mission | Attempts | Input tokens | Output tokens | Cost | Result |\n|---|---|---|---|---|---|\n");
    for (id, m) in &d.missions {
        let cost = m
            .usage
            .cost_usd
            .map_or("n/a".to_string(), |c| format!("${c:.4}"));
        let result = match &m.status {
            MissionStatus::Finished => "finished".to_string(),
            MissionStatus::Failed { reason } => format!("failed: {reason}"),
            MissionStatus::Pending => "pending".to_string(),
            MissionStatus::Running => "running".to_string(),
        };
        let _ = writeln!(
            md,
            "| {id} | {} | {} | {} | {cost} | {result} |",
            m.attempts, m.usage.input_tokens, m.usage.output_tokens
        );
    }
    let t = &d.totals;
    let total_cost = t.cost_usd.map_or("n/a".to_string(), |c| format!("${c:.4}"));
    let _ = writeln!(
        md,
        "\nTotal: {} input tokens, {} output tokens, cost {total_cost}.\n",
        t.input_tokens, t.output_tokens
    );
    token_budget_note(md, d);
}

/// Above this share of `--max-tokens` the report says where the tokens went.
const BUDGET_NOTE_PERCENT: u64 = 80;
const BUDGET_STEP: u64 = 100_000;

/// A mission cut by the budget would have used more than it shows, so the
/// suggestion is 1.5 times what was used, rounded up, and always above the old limit.
fn suggested_max_tokens(used: u64, max_tokens: u64) -> u64 {
    let wanted = used.saturating_add(used / 2).div_ceil(BUDGET_STEP) * BUDGET_STEP;
    wanted.max(max_tokens.saturating_add(BUDGET_STEP))
}

fn token_budget_note(md: &mut String, d: &ReportData) {
    let used = d.totals.input_tokens.saturating_add(d.totals.output_tokens);
    let near = used.saturating_mul(100) > d.max_tokens.saturating_mul(BUDGET_NOTE_PERCENT);
    if d.max_tokens == 0 || !near {
        return;
    }
    let _ = writeln!(
        md,
        "### Token budget\n\nThe run used {used} of `--max-tokens` {} ({}%). Tokens per mission, largest first:\n",
        d.max_tokens,
        used.saturating_mul(100) / d.max_tokens
    );
    let mut per_mission: Vec<(&String, u64)> = d
        .missions
        .iter()
        .map(|(id, m)| (id, m.usage.total_tokens()))
        .collect();
    per_mission.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (id, tokens) in per_mission {
        let _ = writeln!(md, "- {id}: {tokens}");
    }
    let _ = writeln!(
        md,
        "\nFor the next run raise `--max-tokens` to at least {}.\n",
        suggested_max_tokens(used, d.max_tokens)
    );
}

/// The automation package: where it is, the one-time setup and the morning routine.
fn drive_folders_steps(md: &mut String, d: &ReportData) {
    let last = if d.input.google_ads.app_id.trim().is_empty() {
        "S7"
    } else {
        "S8"
    };
    let structure = if d.live.is_some() {
        "S1 edits the campaigns already in the account and keeps their status, adds new ones paused, and pauses the ones this run dropped. S3 and S4 do the same for the fixed ad groups and keywords. S2 enables only the new campaigns, so hold S2 until you are ready to run them. S5 writes a paused ad only where the first fixed keyword of an ad group is new."
    } else {
        "S1 creates the campaigns paused. S2 sets them to Enabled, so hold S2 until you are ready to go live."
    };
    let setup = image_setup_step(d);
    let n = if setup.is_empty() { 4 } else { 5 };
    let _ = writeln!(
        md,
        "## How to import\n\n\
         The package is in `google-ads/automation/{folder}/` on this computer. Nothing was sent to Drive or to Google Ads. `README.xlsx` in that folder has the same steps.\n\n\
         ### Once, to set it up\n\n\
         1. In Google Drive settings, turn on Convert uploads. Upload the whole folder without renaming it.\n\
         2. In Google Ads, Tools, Scripts, create a script and paste `daily-sync.js`.\n\
         3. Run `linkSheets` once. It points every file in `Daily/` and `Structure/` at `0. Feed`.\n\
         {setup}\
         {n}. Open each of those files once and click Allow access.\n\
         {}. In Google Ads Editor, get the recent changes of the account. Paste the output tab of S1 through {last} from `Structure/`, in that order. {structure}\n\
         {}. Before you post, fill what the `Pending` tab of `README.xlsx` lists, such as Customer ID and Max CPC. Review the preview, then post.\n\
         {}. Schedule `main` in the script to run daily, at night.\n\n\
         ### Every morning\n\n\
         Open the files in `Daily/`. Paste into Editor only the ones whose output tab has rows. Most days none do.\n",
        n + 1,
        n + 2,
        n + 3,
        folder = folder_name(&d.input.business.name),
    );
}

/// The account ends this run with an image campaign to create, budget or pause.
fn has_image_campaigns(d: &ReportData) -> bool {
    has_images(d)
        || d.live
            .as_ref()
            .is_some_and(|l| l.baseline.campaigns.iter().any(|c| c.kind.has_images()))
}

/// Step 4 of the drive-folders setup, or nothing without image campaigns.
fn image_setup_step(d: &ReportData) -> &'static str {
    if !has_image_campaigns(d) {
        return "";
    }
    "4. In the script, select `setupImageCampaigns` and click Preview. It reads the `Image Campaigns` and `Image Assets` tabs of `0. Feed` and the pictures in `Images/`, and changes nothing. Read the log: one line per campaign, `created`, `budget updated`, `paused`, `unchanged` or `FAILED` with the Google Ads error. Then click Run. New image campaigns are created paused. A campaign already in the account only gets its budget updated, and one this run dropped is paused.\n"
}

/// The run replaces an App or Demand Gen ad, so `PAUSE_FILE` exists. One source of truth: the
/// exporter itself.
fn has_deferred_pauses(d: &ReportData) -> bool {
    d.layout == ExportLayout::Bulk
        && d.live.as_ref().is_some_and(|l| {
            crate::google::export_editor_pauses(&d.input, &d.account, Some(l)).is_some()
        })
}

/// The heading of the import steps and the paragraph that says which files to use, up to the
/// second Editor step.
fn import_intro(md: &mut String, d: &ReportData, alongside: bool) {
    let last = match d.input.export.status {
        ExportStatus::Paused => "Campaigns arrive paused. Review them before enabling.",
        ExportStatus::Enabled => {
            "Campaigns arrive enabled. They start serving as soon as Google approves the ads."
        }
    };
    let editor = format!(
        "### Google Ads Editor, the whole account\n\n\
         1. Open Google Ads Editor and get the recent changes of the account.\n\
         2. Account, Import, From file, and pick `google-ads/{EDITOR_FILE}`. Review the changes and keep them."
    );
    let scoped = d
        .live
        .as_ref()
        .is_some_and(|l| !l.performance.scope.is_empty());
    let new = "Every campaign in these files is new: this run adds them next to the live account (`--alongside`) and writes no row for a campaign the account already has.";
    if alongside && in_bulk(d) {
        let _ = writeln!(
            md,
            "## How to import\n\n{new} Pick one way, Google Ads Editor (`google-ads/{EDITOR_FILE}`) or the web upload (`google-ads/bulk/`), not both: importing both creates every campaign twice. {last}\n\n{editor}"
        );
    } else if alongside {
        let _ = writeln!(
            md,
            "## How to import\n\n{new} Import them with Google Ads Editor: `google-ads/bulk/` has no file for them, since the web bulk upload has no verified Maximize clicks template (W18). {last}\n\n{editor}"
        );
    } else if scoped {
        let _ = writeln!(
            md,
            "## How to import\n\nThis run replaces only the part of a live account named at the top of Performance data. Import it with Google Ads Editor only: the files in `google-ads/bulk/` would add every Search campaign a second time. A campaign of the scope arrives enabled, a campaign kept only for some of its groups keeps its status, and what this run dropped from the scope arrives paused. Nothing else in the account has a row.\n\n{editor}"
        );
    } else if d.live.is_some() {
        let _ = writeln!(
            md,
            "## How to import\n\nThis run replaces an account that is already live. Import it with Google Ads Editor only: the files in `google-ads/bulk/` would add every Search campaign a second time. Campaigns the plan keeps arrive enabled, new ones follow `export.status`, and what this run dropped arrives paused.\n\n{editor}"
        );
    } else {
        let _ = writeln!(
            md,
            "## How to import\n\nPick one way. The files in `google-ads/bulk/` are for the web upload only: importing them into Editor as well creates every Search campaign twice. {last}\n\n{editor}"
        );
    }
}

fn import_steps(md: &mut String, d: &ReportData) {
    if d.layout == ExportLayout::DriveFolders {
        drive_folders_steps(md, d);
        return;
    }
    // The first `--alongside` run writes only new campaigns, so the web upload works too.
    let alongside = d.live.as_ref().is_some_and(|l| l.performance.plan_fixed);
    import_intro(md, d, alongside);
    if has_images(d) {
        md.push_str(
            "3. Account, Import, Image assets from files, select the folder `google-ads/editor/images`, and choose to import image assets to the root folder: the pictures sit in one subfolder per campaign, which the account does not have, and the default skips them.\n\
             4. For every ad and asset group in the Images table, open its Images field and pick the files listed there. Editor does not take images from a CSV, so this step is by hand. Do it before posting: an App or Demand Gen ad without its pictures (and a Demand Gen ad without the logo) fails to post, its ad group goes up empty and Google Ads shows it with no active ads.\n\
             5. Post the changes. If an ad failed, filter Ads by errors in Editor, attach what is missing and post again.\n",
        );
    } else {
        md.push_str("3. Post the changes.\n");
    }
    if has_deferred_pauses(d) {
        let n = if has_images(d) { 6 } else { 4 };
        let _ = writeln!(
            md,
            "{n}. Wait until each new App and Demand Gen ad shows as posted with its pictures, with no error mark in Editor. Only then get the recent changes, Account, Import, From file, pick `google-ads/{PAUSE_FILE}`, and post. Then check that the old ads show Paused in Google Ads."
        );
    }
    let unverified = d
        .account
        .campaigns
        .iter()
        .any(|c| c.kind == CampaignKind::PerformanceMax);
    if unverified {
        md.push_str("\n> Performance Max rows follow Google's documented Editor headers and have not gone through a real import yet. Check the import preview.\n");
    }
    if d.live.is_none() || (alongside && in_bulk(d)) {
        web_steps(md, d);
    }
}

/// Some campaign of the run is in `google-ads/bulk/`.
fn in_bulk(d: &ReportData) -> bool {
    d.account.campaigns.iter().any(crate::google::in_bulk)
}

/// The web bulk upload of `google-ads/bulk/`, for a run that writes only new campaigns.
fn web_steps(md: &mut String, d: &ReportData) {
    md.push_str(
        "\n### Google Ads on the web, Search campaigns only\n\n\
         1. Open Google Ads, then Tools, Bulk actions, Uploads.\n\
         2. Upload files 1 to 5 of `google-ads/bulk/` in numeric order.\n\
         3. Preview the changes, fix anything Google flags, then apply.\n",
    );
    let (campaign, rows) = crate::google::bulk_negative_counts(&d.account);
    if campaign > 0 {
        let _ = writeln!(
            md,
            "\nFile 4 repeats each campaign negative in every ad group of its campaign, because a campaign level row of the web bulk upload is not verified: {campaign} campaign negatives, {rows} rows written."
        );
    }
    if has_images(d) {
        md.push_str("\nImage and app campaigns are not in files 1 to 5: the web bulk upload takes no image files.\n");
    }
}

/// The reports show a conversion in a Search campaign: something is being measured.
fn search_converts(d: &ReportData) -> bool {
    let Some(live) = &d.live else {
        return false;
    };
    d.account
        .campaigns
        .iter()
        .filter(|c| c.kind == CampaignKind::Search)
        .filter_map(|c| live.performance.campaign(&c.name))
        .any(|p| p.metrics.conversions > 0.0)
}

/// What to check once the account serves, and the reports that let the next run learn from it.
fn after_launch(md: &mut String, d: &ReportData) {
    md.push_str(
        "\n## After launch\n\n\
         **After 2 days.** In Keywords, add the columns First page bid estimate and Top of page bid estimate. \
         A keyword with the status Below first page bid or Rarely shown gets no traffic: raise its ad group CPC to the first page estimate, or pause it if that is more than a customer is worth.\n",
    );
    let search = d
        .account
        .campaigns
        .iter()
        .any(|c| c.kind == CampaignKind::Search);
    if search && !d.input.business.conversion_tracking && !search_converts(d) {
        md.push_str(
            "\nSearch campaigns run with no conversion tracking: Google Ads shows clicks and cost, not which searches bring customers. \
             Set a conversion action (a sign-up, a store click, a sale) before judging them.\n",
        );
    }
    if has_images(d) {
        md.push_str("\nAn ad group or asset group that shows No ads did not get its pictures: attach them in Editor and post again.\n");
    }
    md.push_str(
        "\n**After 14 days.** Export these as CSV for the same period, into one folder, and run `mads optimize <run-dir> --reports <folder>`:\n\n\
         1. Search terms, with match type, campaign, ad group, cost and conversions.\n\
         2. Search keywords, with Quality Score, its three components and the first page bid estimate.\n\
         3. Campaigns segmented by day, with impression share lost to budget and to rank.\n\
         4. Ad groups, one row per ad group.\n\
         5. Ads and assets, with the performance label of every headline and description.\n\
         6. Campaigns segmented by conversion action.\n\
         7. Campaigns segmented by network.\n\n\
         Keep the campaign and ad group names: they link the reports to this run.\n",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        google::{
            AdGroup, BidStrategy, Campaign, Cents, ExportLayout, Intent, Issue, Keyword, MatchType,
            Rsa,
        },
        testutil,
        usage::Usage,
        workspace::{MissionState, MissionStatus},
    };

    fn account() -> Account {
        let group = AdGroup {
            main_keyword: String::new(),
            name: "alamos".into(),
            default_cpc: Cents(150),
            cpc_rationale: "marca conhecida, clique barato".into(),
            final_url: "https://vinellu.com/w/alamos".into(),
            keywords: vec![
                Keyword {
                    text: "alamos".into(),
                    match_type: MatchType::Phrase
                };
                14
            ],
            negatives: vec![],
            rsa: Rsa::default(),
        };
        Account {
            brand_kit: None,
            campaigns: vec![Campaign {
                app_store: None,
                kind: Default::default(),
                asset_groups: Vec::new(),
                name: "Vinellu - Catalogo".into(),
                slug: "vinellu-catalogo".into(),
                intent: Intent::Catalog,
                daily_budget: Cents(3000),
                bid_strategy: BidStrategy::ManualCpc,
                rationale: "intencao alta, maior fatia".into(),
                planned_ad_groups: vec![],
                ad_groups: vec![group],
                negatives: vec![],
                assets: None,
            }],
        }
    }

    fn data(input: &crate::input::Input, account: &Account) -> ReportData {
        let mut missions = std::collections::BTreeMap::new();
        missions.insert(
            "plan".to_string(),
            MissionState {
                status: MissionStatus::Finished,
                attempts: 1,
                usage: Usage {
                    input_tokens: 1200,
                    output_tokens: 300,
                    cost_usd: None,
                },
            },
        );
        missions.insert(
            "campaign:vinellu-catalogo".to_string(),
            MissionState {
                status: MissionStatus::Finished,
                attempts: 2,
                usage: Usage {
                    input_tokens: 5000,
                    output_tokens: 900,
                    cost_usd: Some(0.1234),
                },
            },
        );
        ReportData {
            run_id: "20261001-101200-abc123".into(),
            date: "2026-10-01".into(),
            provider: "anthropic".into(),
            model: Some("claude-sonnet-5-5".into()),
            input: input.clone(),
            account: account.clone(),
            errors: vec![],
            warnings: vec![],
            notes: vec![],
            urls: None,
            missions,
            totals: Totals::default(),
            status: ReportStatus::Success,
            images: Default::default(),
            live: None,
            layout: ExportLayout::Bulk,
            max_tokens: 0,
        }
    }

    fn render_default() -> String {
        let input = testutil::input();
        render_report(&data(&input, &account()))
    }

    fn pinned_group(name: &str, headline: bool) -> AdGroup {
        let mut g = account().campaigns[0].ad_groups[0].clone();
        g.name = name.into();
        let pin = |text: &str, position| crate::google::Pin {
            text: text.into(),
            position,
        };
        if headline {
            g.rsa.headline_pins = vec![pin("Keep", 1)];
            g.rsa.description_pins = vec![pin("Same description", 2)];
        }
        g
    }

    fn pins_md(names: &[(&str, bool)]) -> String {
        let mut acc = account();
        acc.campaigns[0].ad_groups = names.iter().map(|(n, p)| pinned_group(n, *p)).collect();
        render_report(&data(&testutil::input(), &acc))
    }

    #[test]
    fn ad_pins_lists_pinned_headline_and_description() {
        let md = pins_md(&[("tintos", true)]);
        assert!(md.contains("## Ad pins"), "{md}");
        assert!(
            md.contains("- tintos: headline \"Keep\" at 1, description \"Same description\" at 2"),
            "{md}"
        );
    }

    #[test]
    fn ad_pins_says_no_pins_for_a_group_without_pins() {
        let md = pins_md(&[("tintos", true), ("brancos", false)]);
        assert!(md.contains("- brancos: no pins"), "{md}");
    }

    #[test]
    fn ad_pins_collapses_many_groups_without_pins() {
        let md = pins_md(&[
            ("tintos", true),
            ("a", false),
            ("b", false),
            ("c", false),
            ("d", false),
        ]);
        assert!(md.contains("- No pins: a, b, c, d"), "{md}");
        assert!(!md.contains("a: no pins"), "{md}");
    }

    #[test]
    fn ad_pins_is_left_out_without_search_groups() {
        let mut acc = account();
        acc.campaigns[0].kind = CampaignKind::DemandGen;
        let md = render_report(&data(&testutil::input(), &acc));
        assert!(!md.contains("## Ad pins"), "{md}");
    }

    #[test]
    fn after_launch_lists_every_report_kind() {
        let md = render_default();
        for kind in [
            "Search terms",
            "Search keywords",
            "Campaigns segmented by day",
            "Ad groups",
            "Ads and assets",
            "segmented by conversion action",
            "segmented by network",
        ] {
            assert!(md.contains(kind), "missing {kind:?} in {md}");
        }
    }

    #[test]
    fn header_and_status_line() {
        let md = render_default();
        assert!(md.contains("\n# mads report: Vinellu\n"));
        assert!(
            md.contains("20261001-101200-abc123")
                && md.contains("anthropic")
                && md.contains("claude-sonnet-5-5")
        );
        assert!(md.contains("Ready to import"));
    }

    #[test]
    fn the_top_of_the_report_says_to_import_only_the_editor_file() {
        let input = testutil::input();
        let md = render_default();
        assert!(
            md.starts_with(
                "> Import only `google-ads/editor/account.csv` into Google Ads Editor. Do not import the web bulk CSVs (`google-ads/bulk/`) into Editor.\n"
            ),
            "{md}"
        );
        let mut d = data(&input, &account());
        d.layout = ExportLayout::DriveFolders;
        assert!(!render_report(&d).contains("Import only"));
        let mut d = data(&input, &account());
        d.status = ReportStatus::Invalid;
        assert!(!render_report(&d).contains("Import only"));
    }

    #[test]
    fn summary_table_has_one_row_per_campaign() {
        let md = render_default();
        let row = md
            .lines()
            .find(|l| l.starts_with("| Vinellu - Catalogo"))
            .expect("campaign row");
        for cell in ["catalog", "30,00 BRL", "Manual CPC", "| 1 |", "| 14 |"] {
            assert!(row.contains(cell), "{cell} missing in {row}");
        }
    }

    #[test]
    fn after_launch_does_not_deny_conversions_the_reports_show() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        let mut performance = crate::perf::Performance::default();
        performance.campaigns.push(crate::perf::CampaignPerf {
            name: account().campaigns[0].name.clone(),
            ..Default::default()
        });
        d.live = Some(Live {
            baseline: account(),
            performance,
        });
        assert!(
            render_report(&d).contains("no conversion tracking"),
            "no conversion in the reports: the advice stands"
        );
        if let Some(live) = &mut d.live {
            live.performance.campaigns[0].metrics.conversions = 3.0;
        }
        assert!(!render_report(&d).contains("no conversion tracking"));
    }

    #[test]
    fn an_alongside_run_offers_the_web_upload_only_when_bulk_has_its_campaigns() {
        let mut d = data(&testutil::input(), &account());
        d.live = Some(Live {
            baseline: Account::default(),
            performance: crate::perf::Performance {
                alongside: true,
                plan_fixed: true,
                ..Default::default()
            },
        });
        let md = render_report(&d);
        assert!(
            md.contains("Pick one way, Google Ads Editor (`google-ads/editor/account.csv`) or the web upload (`google-ads/bulk/`), not both"),
            "{md}"
        );
        assert!(md.contains("### Google Ads on the web"), "{md}");
        assert!(!md.contains("Google Ads Editor only"), "{md}");
        // Maximize clicks has no verified bulk template: bulk/ has no file, Editor is the way.
        d.account.campaigns[0].bid_strategy = BidStrategy::MaximizeClicks { max_cpc: None };
        let md = render_report(&d);
        assert!(
            md.contains(
                "Import them with Google Ads Editor: `google-ads/bulk/` has no file for them"
            ),
            "{md}"
        );
        assert!(!md.contains("### Google Ads on the web"), "{md}");
    }

    #[test]
    fn an_optimize_run_reports_its_data_its_changes_and_imports_with_editor_only() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        let mut baseline = account();
        baseline.campaigns[0].daily_budget = Cents(5000);
        d.live = Some(Live {
            baseline,
            performance: Default::default(),
        });
        let md = render_report(&d);
        for needle in [
            "## Performance data",
            "## Changes",
            "daily budget 50,00 to 30,00",
            "Google Ads Editor only",
        ] {
            assert!(md.contains(needle), "missing {needle}");
        }
        assert!(
            !md.contains("Upload files 1 to 5"),
            "no web upload over a live account"
        );
        let plain = render_default();
        assert!(!plain.contains("## Changes") && plain.contains("Upload files 1 to 5"));
    }

    #[test]
    fn after_launch_says_what_to_check_and_what_to_export() {
        let md = render_default();
        let at = md.find("## After launch").expect("after launch section");
        let section = &md[at..];
        for needle in [
            "First page bid estimate",
            "Rarely shown",
            "Search terms",
            "Quality Score",
            "no conversion tracking",
        ] {
            assert!(section.contains(needle), "after launch misses {needle}");
        }

        let mut input = testutil::input();
        input.business.conversion_tracking = true;
        let md = render_report(&data(&input, &account()));
        assert!(!md.contains("no conversion tracking"));
    }

    #[test]
    fn bids_are_labeled_as_estimates_with_their_rationale() {
        let md = render_default();
        assert!(md.contains("estimates"), "must say bids are estimates");
        assert!(
            md.contains("alamos")
                && md.contains("1,50")
                && md.contains("marca conhecida, clique barato")
        );
        assert!(md.contains("intencao alta, maior fatia"));
    }

    #[test]
    fn validation_groups_by_code_with_counts_and_at_most_five_examples() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        d.errors = (0..7)
            .map(|i| {
                Issue::error(
                    "E01",
                    format!("campaigns[0].h[{i}]"),
                    "31 chars, limit is 30",
                )
            })
            .collect();
        d.warnings = vec![Issue::warning("W01", "campaigns[0].x", "third-party term")];
        d.status = ReportStatus::Invalid;
        let md = render_report(&d);
        assert!(md.contains("E01 (7)") && md.contains("W01 (1)"));
        assert_eq!(md.matches("campaigns[0].h[").count(), 5);
        assert!(md.contains("and 2 more"));
        assert!(md.contains("Not exported"));
    }

    #[test]
    fn notes_are_listed_under_validation() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        d.notes = vec!["skipped negative 'vinellu'".into()];
        assert!(render_report(&d).contains("skipped negative 'vinellu'"));
    }

    #[test]
    fn url_check_is_skipped_or_listed() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        assert!(render_report(&d).contains("skipped"));
        d.urls = Some(vec![
            UrlResult {
                url: "https://vinellu.com/w/alamos".into(),
                status: Some(200),
                ok: true,
                allow: false,
            },
            UrlResult {
                url: "https://vinellu.com/gone".into(),
                status: Some(404),
                ok: false,
                allow: false,
            },
        ]);
        let md = render_report(&d);
        assert!(
            md.contains("| https://vinellu.com/w/alamos | 200 |")
                && md.contains("| https://vinellu.com/gone | 404 |")
        );
    }

    #[test]
    fn usage_lists_missions_and_shows_cost_only_when_known() {
        let md = render_default();
        let plan = md
            .lines()
            .find(|l| l.starts_with("| plan "))
            .expect("plan row");
        assert!(
            plan.contains("1200") && plan.contains("300") && plan.contains("n/a"),
            "{plan}"
        );
        let camp = md
            .lines()
            .find(|l| l.starts_with("| campaign:vinellu-catalogo"))
            .expect("campaign row");
        assert!(camp.contains("| 2 |") && camp.contains("$0.1234"), "{camp}");
    }

    fn with_budget(max_tokens: u64, input_tokens: u64) -> String {
        let input = testutil::input();
        let mut d = data(&input, &account());
        d.max_tokens = max_tokens;
        d.totals.input_tokens = input_tokens;
        d.totals.output_tokens = 0;
        render_report(&d)
    }

    #[test]
    fn budget_note_lists_missions_and_suggests_a_new_max() {
        let md = with_budget(1000, 900);
        assert!(md.contains("### Token budget"), "{md}");
        assert!(md.contains("used 900 of `--max-tokens` 1000 (90%)"), "{md}");
        assert!(md.contains("- plan: "), "{md}");
        assert!(
            md.contains("raise `--max-tokens` to at least 101000"),
            "{md}"
        );
    }

    #[test]
    fn no_budget_note_under_80_percent() {
        assert!(!with_budget(1000, 700).contains("Token budget"));
    }

    #[test]
    fn no_budget_note_without_max_tokens() {
        assert!(!with_budget(0, 900).contains("Token budget"));
    }

    #[test]
    fn the_suggested_max_is_never_below_the_old_one_plus_a_step() {
        assert_eq!(suggested_max_tokens(2_000_000, 3_500_000), 3_600_000);
        assert_eq!(suggested_max_tokens(4_000_000, 4_000_000), 6_000_000);
    }

    #[test]
    fn failed_missions_are_listed_with_the_resume_hint() {
        let input = testutil::input();
        let mut d = data(&input, &account());
        d.missions.insert(
            "campaign:x".into(),
            MissionState {
                status: MissionStatus::Failed {
                    reason: "max turns".into(),
                },
                attempts: 2,
                usage: Usage::default(),
            },
        );
        d.status = ReportStatus::Incomplete;
        let md = render_report(&d);
        assert!(md.contains("campaign:x") && md.contains("max turns") && md.contains("--resume"));
    }

    #[test]
    fn import_instructions_are_present_and_there_is_no_em_dash() {
        let md = render_default();
        assert!(md.contains("Bulk actions") && md.contains("numeric order"));
        assert!(!md.contains('\u{2014}'));
    }

    #[test]
    fn restricted_categories_get_their_section_and_exception_text() {
        let mut input = testutil::input();
        assert!(!render_report(&data(&input, &account())).contains("## Restricted categories"));
        input.business.restricted = vec![crate::input::RestrictedCategory::Alcohol];
        let md = render_report(&data(&input, &account()));
        assert!(md.contains("## Restricted categories"), "{md}");
        assert!(md.contains("Google Ads restricted content: Alcohol."));
        assert!(md.contains("> Vinellu (https://vinellu.com): App social de vinhos com reviews, safras e harmonização."));
        assert!(md.contains("Request exception"));
    }

    fn with_demand_gen(mut account: Account) -> Account {
        use crate::google::{AspectRatio, AssetGroup, CampaignKind, ImageBrief};
        let brief = ImageBrief {
            id: "brinde".into(),
            ratio: AspectRatio::Square,
            prompt: "two adults toasting".into(),
            reference: None,
            file: Some("images/feed/tintos-brinde.jpg".into()),
        };
        let mut c = account.campaigns[0].clone();
        c.name = "Feed".into();
        c.slug = "feed".into();
        c.kind = CampaignKind::DemandGen;
        c.ad_groups = vec![];
        c.asset_groups = vec![AssetGroup {
            name: "Tintos".into(),
            final_url: "https://vinellu.com".into(),
            business_name: "Vinellu".into(),
            headlines: vec!["H".into()],
            long_headlines: vec![],
            descriptions: vec!["D".into()],
            search_themes: vec![],
            images: vec![brief],
        }];
        account.campaigns.push(c);
        account
    }

    #[test]
    fn the_report_says_why_there_are_no_image_campaigns_without_a_logo() {
        let mut input = testutil::input();
        input.logo = None;
        let md = render_report(&data(&input, &account()));
        let line = "Image campaigns were not planned: `business.toml` has no `[brand] logo`.";
        assert!(md.contains(line), "{md}");
        input.logo = Some("logo.png".into());
        let md = render_report(&data(&input, &account()));
        assert!(!md.contains(line), "{md}");
        input.logo = None;
        let md = render_report(&data(&input, &with_demand_gen(account())));
        assert!(!md.contains(line), "{md}");
    }

    #[test]
    fn image_ads_must_get_their_pictures_before_posting() {
        let mut input = testutil::input();
        input.logo = Some("logo.png".into());
        let md = render_report(&data(&input, &with_demand_gen(account())));
        assert!(md.contains("before posting"), "{md}");
        assert!(md.contains("no active ads"), "{md}");
        assert!(md.contains("filter Ads by errors"), "{md}");
        assert!(
            md.contains("|\n\nDemand Gen ads and Performance Max asset groups also take the logo"),
            "the logo line must not join the table: {md}"
        );
    }

    #[test]
    fn import_steps_follow_the_export_status() {
        let mut input = testutil::input();
        let paused = render_report(&data(&input, &account()));
        assert!(paused.contains("arrive paused"), "{paused}");
        input.export.status = crate::input::ExportStatus::Enabled;
        let enabled = render_report(&data(&input, &account()));
        assert!(!enabled.contains("arrive paused"), "{enabled}");
        assert!(enabled.contains("arrive enabled"), "{enabled}");
    }

    #[test]
    fn bulk_import_steps_count_campaign_negatives_written_per_group() {
        let mut a = account();
        let neg = |t: &str| Keyword {
            text: t.into(),
            match_type: MatchType::Phrase,
        };
        a.campaigns[0].negatives = vec![neg("jobs"), neg("free")];
        let mut second = a.campaigns[0].ad_groups[0].clone();
        second.name = "other".into();
        a.campaigns[0].ad_groups.push(second);
        let md = render_report(&data(&testutil::input(), &a));
        assert!(md.contains("2 campaign negatives, 4 rows written"), "{md}");
    }

    #[test]
    fn no_campaign_negative_line_without_campaign_negatives() {
        let md = render_default();
        assert!(!md.contains("campaign negatives,"), "{md}");
    }

    #[test]
    fn drive_folders_import_steps_name_the_package_folder() {
        let mut d = data(&testutil::input(), &account());
        d.layout = ExportLayout::DriveFolders;
        let md = render_report(&d);
        for needle in [
            "google-ads/automation/Vinellu Ads Automation/",
            "Convert uploads",
            "paste `daily-sync.js`",
            "Run `linkSheets` once",
            "Allow access",
            "S1 through S7",
            "Schedule `main`",
            "Every morning",
            "Paste into Editor only the ones whose output tab has rows",
        ] {
            assert!(md.contains(needle), "missing {needle}: {md}");
        }
        d.input.google_ads.app_id = "com.vinellu.app".into();
        assert!(render_report(&d).contains("S1 through S8"));
        assert!(!md.contains("Upload files 1 to 5"), "{md}");
        assert!(!md.contains("Estrutural"), "{md}");
        assert!(!md.contains('\u{2014}'), "{md}");
    }

    #[test]
    fn drive_folders_import_steps_run_setup_image_campaigns_in_preview_first() {
        let mut input = testutil::input();
        input.logo = Some("logo.png".into());
        let mut d = data(&input, &with_demand_gen(account()));
        d.layout = ExportLayout::DriveFolders;
        let md = render_report(&d);
        let steps = &md[md.find("## How to import").expect("import section")..];
        let link = steps
            .find("Run `linkSheets` once")
            .expect("linkSheets step");
        let setup = steps.find("`setupImageCampaigns`").expect("setup step");
        assert!(link < setup, "{md}");
        for needle in ["Preview", "created paused", "Images/"] {
            assert!(md.contains(needle), "missing {needle}: {md}");
        }
        assert!(!md.contains("Image assets from files"), "{md}");
        assert!(!md.contains("Attach each file"), "{md}");
        let search_only = data(&input, &account());
        let mut search_only = search_only;
        search_only.layout = ExportLayout::DriveFolders;
        assert!(!render_report(&search_only).contains("setupImageCampaigns"));
    }

    #[test]
    fn drive_folders_import_steps_over_a_live_account_edit_instead_of_create() {
        let mut d = data(&testutil::input(), &account());
        d.layout = ExportLayout::DriveFolders;
        let fresh = render_report(&d);
        assert!(fresh.contains("S1 creates the campaigns paused"), "{fresh}");
        d.live = Some(Live {
            baseline: account(),
            performance: Default::default(),
        });
        let md = render_report(&d);
        for needle in [
            "google-ads/automation/Vinellu Ads Automation/",
            "S1 edits the campaigns already in the account",
            "pauses the ones this run dropped",
            "S2 enables only the new campaigns",
        ] {
            assert!(md.contains(needle), "missing {needle}: {md}");
        }
        assert!(!md.contains("S1 creates the campaigns paused"), "{md}");
        assert!(!md.contains("Upload files 1 to 5"), "{md}");
        assert!(!md.contains('\u{2014}'), "{md}");
    }

    fn strategy_data(intent: crate::input::strategy::StrategyIntent) -> ReportData {
        use crate::google::PlannedAdGroup;
        let mut input = testutil::input();
        input.strategy = Some(crate::input::strategy::Strategy {
            name: "need".into(),
            intent,
            products: vec!["https://vinellu.com/w/alamos".into()],
            min_share: 80,
            prose: String::new(),
        });
        let campaign = |name: &str, intent: Intent, budget: u64, ids: &[&str]| {
            let mut c = account().campaigns.remove(0);
            c.name = name.into();
            c.intent = intent;
            c.daily_budget = Cents(budget);
            c.planned_ad_groups = vec![PlannedAdGroup {
                name: "g".into(),
                theme: "t".into(),
                entity_ids: ids.iter().map(|i| i.to_string()).collect(),
                final_url: "https://vinellu.com/w/alamos".into(),
            }];
            c
        };
        let a = Account {
            brand_kit: None,
            campaigns: vec![
                campaign("Brand", Intent::Brand, 2000, &[]),
                campaign("Alamos", Intent::Catalog, 6400, &["alamos-malbec"]),
                campaign("Rest", Intent::Catalog, 1600, &["luigi-bosca"]),
            ],
        };
        data(&input, &a)
    }

    #[test]
    fn a_strategy_run_reports_the_strategy_and_the_share_its_products_got() {
        use crate::input::strategy::StrategyIntent;
        for (intent, word) in [
            (StrategyIntent::Purchase, "purchase"),
            (StrategyIntent::Consideration, "consideration"),
        ] {
            let md = render_report(&strategy_data(intent));
            assert!(md.contains("## Strategy"), "{md}");
            assert!(md.contains("need") && md.contains(word), "{md}");
            assert!(md.contains("https://vinellu.com/w/alamos"), "{md}");
            assert!(
                md.contains(
                    "Product campaigns got 80% of the non-brand budget (asked for at least 80%)."
                ),
                "{md}"
            );
        }
    }

    #[test]
    fn a_run_without_a_strategy_has_no_strategy_section() {
        assert!(!render_default().contains("## Strategy"));
    }

    #[test]
    fn a_run_that_replaces_no_ad_has_no_pause_file_step() {
        let md = render_default();
        assert!(!md.contains("pause-old-ads.csv"), "{md}");
        assert!(!md.contains("Pictures first"), "{md}");
    }
}
