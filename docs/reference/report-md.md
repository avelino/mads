# report.md

Look up every section of `report.md`, in the order `mads` writes them, and when each one appears.

`mads generate`, `mads export`, `mads generate --resume` and `mads optimize` write `report.md` at the root of the run directory. The text is fixed in `crates/mads-core/src/report.rs` and `report_live.rs`. Money columns use `export.decimal_comma` and the `budget.currency` of `business.toml`.

## Status line

Every report has one status line under the title. The status comes from the exit code of the run.

| Exit code | Status line |
|---|---|
| `0` | `Ready to import. Review the files in google-ads/ before uploading.` |
| `3` | `Not exported: the account has errors. Fix them and run mads export <run-dir>, or generate again.` |
| any other | `Incomplete: some missions failed. Run mads generate --resume <run-dir> to retry only those.` |

## Section order

| # | Section | Appears when |
|---|---|---|
| 1 | Import notice (a quote line before the title) | The layout is the default bulk layout and the status is `0`. |
| 2 | Title and run line | Always. The title is `mads report: <business name>`. The line holds run id, date, provider and model (`default` when none is set). |
| 3 | Status line | Always. |
| 4 | Summary | Always. |
| 5 | Business file | `mads optimize --business` runs only. It is written right before Performance data. |
| 6 | Performance data | `mads optimize` and `mads generate --alongside` runs only. |
| 7 | Drift since the last run | `mads optimize` runs with drift to report. It is written right after Performance data. |
| 8 | Searches of the new products | Runs of `mads generate --alongside` with a search terms report (`before this run`), and later `mads optimize` runs of one (`before and now`). A first run without that report says it has no baseline. |
| 9 | Before enabling the new campaigns | The first run of `mads generate --alongside`. |
| 10 | Negatives suggested for the live campaigns | The first run of `mads generate --alongside`, when `gaps.toml` suggests a negative for an approved product. |
| 11 | Budget and bids | Always. |
| 12 | Strategy | The run follows a strategy. |
| 13 | Changes | `mads optimize` runs only. |
| 14 | Ad pins | The account has a Search ad group whose ad the files write. |
| 15 | Validation | Always. |
| 16 | URL check | Always. |
| 17 | Restricted categories | `business.toml` lists a restricted category. |
| 18 | Images | The account has a campaign that is not Search. |
| 19 | Usage | Always. |
| 20 | How to import | Always. |
| 21 | After launch | Always. |

## Import notice

The notice is `Import only google-ads/editor/account.csv into Google Ads Editor. Do not import the web bulk CSVs (google-ads/bulk/) into Editor.` A run with the drive-folders layout has no notice.

## Summary

One row per campaign.

| Column | Value |
|---|---|
| Campaign | Campaign name. |
| Format | `Search`, `Performance Max`, `Demand Gen` or `App - Installs`. |
| Intent | `brand`, `catalog`, `generic` or `competitor`. |
| Daily budget | Budget and currency. |
| Bidding | `Manual CPC`, `Maximize clicks` or `Maximize conversions`. |
| Groups | Ad groups plus asset groups. |
| Keywords | Keywords across all ad groups. |

## Business file

A short section for `mads optimize --business <TOML>`. It says the input of the run came from that path and lists the top level keys that differ from the input of the base run: `goal`, `budget` (daily, max CPC and the targets), `strategy` (added, removed or changed), the number of catalog rows and the apps. When none differs, it says so. A run without `--business` has no such section.

## Performance data

This section opens with the report window (`Reports from <start> to <end> (<n> days).`) and one bullet per report file with its kind and row count. Kinds are `SearchTerms`, `Keywords`, `Campaigns`, `CampaignsByDay`, `AdGroups`, `Assets`, `Ads`, `ConversionActions` and `Networks`. Details are in [Google Ads reports](google-ads-reports.md).

It adds these lines only when they apply.

| Line | Meaning |
|---|---|
| `skipped <file>` | A CSV that no report type matched. |
| `<file>: app events from the product analytics` | The file read through `--app-events`. |
| `This run is limited to: ... Everything else is left as it is.` | First line of Performance data, only when the run used `--only-campaign` or `--only-group`. It lists the campaigns and the `Campaign / Group` pairs of the scope. The campaigns outside it show in `Not part of this run`, and nothing else in the report says they change. With `--pause-outside-run` or `--outside-budget`, the sentence ends with `Campaigns outside the scope are changed only by <flags>, and the report lists which ones.` instead, because those flags give campaigns outside the scope a row. The `Mode: --no-new-campaigns` line is left out, because the scope implies it. |
| `Mode: --no-new-campaigns, ...` | Only when the run used `--no-new-campaigns`: the run changes only the campaigns that already run, and budget left under `budget.daily` stays unused. |
| `The reports cover different dates...` | The reports have different windows, so cost hidden from search terms is left out. |
| `Not part of this run, left as they are: ...` | Live campaigns outside the run. |
| `Too little data to judge results (under 14 days or 100 clicks, and under 30 conversions)...` | A campaign with thin data. Only its structure changed. |
| `Check the conversion action of ...` | A campaign pays for clicks whose result Google Ads does not see. |
| `What the numbers say:` | The findings, one bullet each. Ad findings read `<campaign> / <group>: replace the assets rated Low: <texts>`. |

## Searches of the new products

In the first run of `mads generate --alongside`, `Searches of the new products before this run` is the baseline: for each approved product, every search `mads gaps`' matcher ties to it, in every campaign of the account (a search that names several products gives each an equal share), with clicks, impressions, CTR, cost and conversions, and the reports' period. It is stored in `workspace.json` (`live.performance.demand_before`) and inherited by every later `mads optimize` of the run.

In such a later run, `Searches of the new products, before and now` reads the same searches in the new reports (`demand_now`) and gives per product the clicks before and now (a day with two decimals when both periods are known, else the whole total), the clicks now in the run's campaigns and in the live ones (a campaign of the run outside an `--only-campaign` scope counts as the run's), cost and conversions before and now, and a reading. When either report period is unknown the reading is `cannot compare: the reports do not state their period`. Otherwise it is `no click yet in the new campaigns` when they got none, `added demand` when the clicks a day of those searches across the account grew by 10% or more, `fewer searches` when they fell by 10% or more, else `moved demand`. Exactly 10% counts, compared in whole numbers (clicks times the other period's days), and from zero clicks any click is growth. A line says clicks also move with season, bids and ad position, so a reading is a hint, not proof. When the later run has no search terms report, the section says there is nothing to compare with the baseline. Product and campaign names are escaped for Markdown tables and bold text.

In every run of the mode, a missing keywords report adds the line `No keywords report: E52 could not check the keywords of the live campaigns...`.

## Before enabling the new campaigns

A fixed checklist in the first run of `mads generate --alongside`: the same conversion goals as the live campaigns; the same locations, languages and networks (Search partners and the Display Network on or off the same way); AI Max for Search off; judge only after 14 days or 2 to 3 conversion cycles, whichever is longer.

## Negatives suggested for the live campaigns

The first run of `mads generate --alongside` lists the `live_negative` of `gaps.toml`, keeping only the keywords that are a seed of an approved product of the same block, merged by campaign: each campaign in bold, then one `[kw]` a line under it. Campaign names and keywords are escaped for Markdown.

```markdown
- **Vinellu - Marca**
  - [alamos malbec]
  - [alamos malbec preço]
```

No file has them: the advertiser adds them by hand as exact negatives once the new campaigns have run a few days.

## Drift since the last run

Lists what changed in the live account since the base run exported it. The cause is stated as `changed outside mads (by hand or by auto-applied recommendations)`. One bullet per difference.

| Bullet shape | Meaning |
|---|---|
| `<name>: daily budget is <n>% higher\|lower than the last run exported` | Budget changed. |
| `<name>: bids with <strategy>, the last run exported <strategy>` | Bid strategy changed. |
| `<name>: paused, the last run exported it enabled` | Paused by hand. |
| `<name>: removed in Google Ads` | Deleted live. |
| `<name>: enabled, the last run dropped it and exported it paused` | Enabled by hand. |
| `<campaign> / <group>: <ad type> runs on <live url>, the last run exported <exported url>` | An enabled ad of the group runs on another page than the exported one. |
| `the daily budgets of the enabled campaigns add up to <n>% of the daily budget of this run` | Total budget gap. |

## Budget and bids

Opens with a fixed warning that budget shares and CPCs are estimates. Then, for each campaign, its rationale and one bullet per ad group with its CPC and the reason.

## Strategy

Shows the strategy name and intent, the product URLs, and the line `Product campaigns got <n>% of the non-brand budget (asked for at least <min>%).` See [Strategies](../explanation/strategies.md) for the why.

## Changes

Compares the new account with the account that ran. One block per campaign.

| Block | Meaning |
|---|---|
| `**<name>**: new campaign.` | The base run had no such campaign. |
| `**<name>**: no change.` | Nothing differs. |
| `**<name>**` with bullets | Budget, ad group, keyword, asset group and negative changes. |
| `<group>: headlines kept <n>, removed <texts>, new <texts>` | The ad texts that changed. The same for `descriptions`, and for the long headlines of an asset group. |
| `<group>: final URL <old> to <new>` | A kept Search ad group or Demand Gen asset group moves to another page (a trailing `/` is no move). It is the base run URL on the left. A held Search rewrite and an App group get no such line. |
| `<group>: headline pins <text> at <n>` | The pins changed. `pins removed` when the new ad has none. The same for `description pins`. |
| `<group>: the new ad runs next to the old one for <n> days, both enabled. When the test should end, ...` | A Search group got a new ad and the old one ran no text rated Low. The file has no row for the old ad. The line tells you to pause the weaker ad by hand. |
| `<group>: the new ad is left out of the files because the group already serves 3 ads and the ad this run exported has no finding: ...` | A Search ad was rewritten in a group that serves three ads, and the ad this run exported has no finding. The files carry no new ad and no `Paused` row for that ad. Another serving ad that a `TrailingAd` names still gets its own pause line. |
| `<group>: the new ad is left out of the files because guardrails.rewrite_only_on_findings is on and the ad this run exported has no finding: ...` | A Search ad was rewritten with no finding and the key is on. The files carry no new ad and no `Paused` row for the exported ad, whatever the number of ads the group serves. Another serving ad that a `TrailingAd` names still gets its own pause line. |
| `<group>: the live ad <headline> is paused by the import, ...` | The Ads report shows a live ad that is not the one this run exported, and the file carries a `Paused` row for it. |
| `<group>: the ad converts, so the import keeps it: no new ad and the old one is not paused. Swap the texts rated Low by hand in Google Ads: ...` | An App ad group converts (10 conversions or more) and its only finding is texts rated Low. The files carry no new ad and no `Paused` row. The texts listed are the ones to swap in Google Ads. |
| `<group>: the ad changed in Google Ads since the last run, so the import leaves it alone: ...` | The Assets report shows a text of the base run's App ad is gone from the live ad and another one took its place, so the ad was edited by hand. The files carry no new ad and no `Paused` row. The next run needs a fresh base run, or edit the ad by hand. |
| `> **Pictures first.** This run replaces the ad of these App and Demand Gen groups: ...` | First lines of Changes, whenever a group got a new App or Demand Gen ad, even with no Images table. Editor takes no pictures and no logo from a CSV, so the new ad fails to post until you attach them. It names the groups. |
| `<group>: the live <ad type> on <page> (ad id <id>) is paused by the second import (...), after the new ad posts` | A Demand Gen or App group got a new ad. `editor/pause-old-ads.csv` carries one `Paused` row per live ad the Ads report lists (image ads only on Demand Gen), with the ad's type, page and texts. The ad id is for you to check the target: the file has no ad id column, Editor matches by content. |
| `<group>: the live <ad type> on <page> (ad id <id>) stays on, because the Editor file cannot write that ad type ...` | A Demand Gen group got a new ad and this live video or carousel ad is not replaced or paused. It keeps serving next to the new image ad. The line also appears when these are the only live ads of the group, and then no `Paused` row is written. |
| `<group>: the live Demand Gen video ad on <page> (ad id <id>) was built from the image ad above ...` | The video ad has the headlines and descriptions of the live image ad that is paused. Editor matches the pause by content, so the second import likely pauses it too. Check its status in Google Ads and enable it again if it was not meant to stop. A video ad with other texts gets the `stays on` line. |
| `<group>: the Ads report lists an enabled Demand Gen video ad <id> on <page>. The Editor file writes no new enabled ...` | The import writes no new video ad and no `Paused` row for this live one, so it keeps serving as it is. Move it to the planned page or pause it by hand in Google Ads. |
| `<group>: the old ad is paused by the import. The Ads report lists no ad for this group, ...` | The same, and the Ads report has no ad for the group. The `Paused` row names the ad of the last run and may miss the live one. In the bulk layout the row is in `editor/pause-old-ads.csv`. |
| `**<name>**: the reports show this campaign, but the Ads report lists no ad for it. ...` | A Demand Gen or App campaign is in the reports and the Ads report has no row for it. Its live ads are unknown, so pause rows fall back to the last run. Export the Ads report with every ad type. |
| `<group>: the old ad is paused by the import` | The group got a new ad and the file carries a `Paused` row for the old one: a Search ad that ran texts rated Low or trails the best ad of its group, or an App or Demand Gen ad. |
| `**<name>** is paused in Google Ads and comes enabled` | The live campaign was paused and the import enables it. |
| `**<name>**: dropped, paused by the Editor import.` | The plan no longer has it. |
| `**<name>**: outside this run, paused by the import (--pause-outside-run).` | Written only with that flag. |
| `**<name>**: outside this run, daily budget <old> to <new> by the import (--outside-budget).` | Written only with that flag. When the reports give no budget for the campaign, the line reads `daily budget set to <new>`. The campaign is left out of the list of campaigns left as they are. |

## Ad pins

One line per Search ad group whose ad the files write, with each pinned text and its position: `<group>: headline "<text>" at <n>, description "<text>" at <n>`. A group with no pins reads `<group>: no pins`. With more than 3 such groups, one line lists them: `No pins: <group>, <group>`. A group whose new ad is held back (see Changes) is left out. The section is placed after Changes, or after Strategy when the run is not an optimize run.

## Validation

Without issues the section reads `No errors and no warnings.` Otherwise it has `Errors`, `Warnings` and `Notes` groups. Errors and warnings are grouped by code as `**CODE (count)**`. Each code lists up to 5 examples as `path: message`, then `and <n> more`. The codes are in [Validation rules](validation-rules.md).

## URL check

A table of URL and status. The status is the HTTP code or `unreachable`. The section reads `skipped` when the check did not run.

## Restricted categories

Names the policies listed in `business.toml`, explains that Google may refuse items at upload, and gives a ready exception request to paste into Editor. See [Restricted categories](../explanation/restricted-categories.md).

## Images

Shows the image model, how many images were generated and how many reused. A table follows with the columns Campaign, Asset group, Image, Ratio, Reference and File. A picture with no file shows `missing`. A line about `editor/images/logo.png` appears for Demand Gen and Performance Max when the business has a logo.

## Usage

One row per mission with attempts, input tokens, output tokens, cost and result. The result is `finished`, `failed: <reason>`, `pending` or `running`. Cost is `n/a` when the provider reports none. A `Total` line closes the section.

When the run used more than 80% of `--max-tokens`, a "Token budget" block follows the `Total` line. It lists the tokens of each mission, largest first, and the `--max-tokens` to try next. It does not appear without a limit, and `mads export` does not write it.

## How to import

The text depends on the layout and the run.

| Case | Content |
|---|---|
| Default layout | Editor steps for `google-ads/editor/account.csv`, then the web bulk steps for files 1 to 5 of `google-ads/bulk/`. The first line says whether campaigns arrive paused or enabled, from `export.status`. When a Search campaign has campaign negatives, a line says how many there are and how many rows file 4 writes. |
| Default layout, optimize run | Editor steps only. The bulk files would add every Search campaign again. |
| Image campaigns | Extra steps to import `google-ads/editor/images` and attach pictures by hand. |
| Performance Max | A note that its rows have not gone through a real import. |
| Drive-folders layout | The setup steps and the morning routine of the [automation package](automation-package.md). |

The steps are in [Import into Google Ads Editor](../how-to/import-into-google-ads-editor.md).

## After launch

| Block | Appears when |
|---|---|
| `After 2 days` (bid estimate columns, Below first page bid) | Always. |
| No conversion tracking warning | A Search campaign exists, `conversion_tracking` is off and the reports show no Search conversion. |
| `No ads` warning | The account has image campaigns. |
| `After 14 days` (seven reports to export, then `mads optimize <run-dir> --reports <folder>`) | Always. |

## Next

- [Review a run](../how-to/review-a-run.md)
- [Output files](output-files.md)
- [Exit codes and errors](exit-codes-and-errors.md)
