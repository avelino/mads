# Google Ads Editor file

Look up the exact format of `google-ads/editor/account.csv`, the one file you import into Google Ads Editor.

Source: `crates/mads-core/src/google/editor.rs`.

## Where it is written

| Item | Value |
|---|---|
| Path | `out/<run>/google-ads/editor/account.csv` |
| Layout | Only with the default `--layout bulk`. `--layout drive-folders` writes the [automation package](automation-package.md) instead |
| Empty account | No file |
| Pictures | `editor/images/`, not referenced by the file. Editor neither exports nor imports the link between an ad and its images |

The five CSVs in `google-ads/bulk/` are for the web bulk upload only. Never import both sets, see [Bulk upload format](bulk-upload-format.md).

## Encoding

| Property | Value |
|---|---|
| Character encoding | UTF-16 LE with a byte order mark (`FF FE`) |
| Separator | Tab |
| Line ending | LF |
| Quoting | A field is wrapped in double quotes when it holds a comma, a quote, a tab or a line break. Quotes inside are doubled |
| Money | Dot and 2 decimals, such as `250.00`. `export.decimal_comma` does not change it |
| Row type column | None. The filled columns say what a row is |
| Empty cell | Leaves the field as it is in the account |

## Verification level

| Rows | Status |
|---|---|
| Search, App | Match a real export of Editor 2.13.3 |
| Demand Gen | A file with Search, App and Demand Gen imported into Editor 2.13.3 with no error and every entity counted |
| Performance Max | Follow Google's documented headers, not imported yet |
| `Business name`, `Long headline 1` to `5` | Documented by Google, not seen in a real export |
| `Conversion action`, `Target CPA` | Added only for an in-app action goal. Names not verified against Editor |

## Columns

In this order:

| Group | Columns |
|---|---|
| Campaign | `Campaign`, `Campaign Type`, `Networks`, `Budget`, `Budget type`, `EU political ads`, `Languages`, `Bid Strategy Type`, `App campaign store`, `App campaign package name`, `Campaign optimization`, `Final URL suffix` |
| Ad group | `Ad Group`, `Max CPC`, `Max CPM`, `Target CPV`, `Target CPM`, `Ad Group Type` |
| Targeting | `Location`, `Keyword`, `Criterion Type` |
| Ad | `Final URL`, `Ad type`, `Headline 1` to `5`, `Description 1` to `5` |
| Asset group | `Asset Group`, `Headline 6` to `15` |
| Search ad | `Path 1`, `Path 2` |
| Status | `Campaign Status`, `Ad Group Status`, `Asset Group Status`, `Status` |
| Last | `Business name`, `Long headline 1` to `5` |
| Only with an in-app action goal | `Conversion action`, `Target CPA` |

The two in-app columns come after all the others, and only when some App campaign has `optimize_for = "in_app_actions"`. Without such a campaign the header stays the same.

## Rows per campaign type

Each campaign writes one campaign row, then its location rows, then the rows below.

| Campaign type | `Campaign Type` | Rows after the campaign and locations |
|---|---|---|
| Search | `Search` | Per ad group: an ad group row, one keyword row per keyword, one negative row per effective negative, one `Responsive search ad` row |
| App installs | `App - Installs` | Per asset group: an ad group row and an `App ad for installs` row |
| Demand Gen | `Demand Gen` | Per asset group: an ad group row and a `Demand Gen image ad` row. In `mads optimize`, when the plan replaced the ad (texts, page or business name), a `Paused` row for each enabled live image ad the Ads report lists, with the report's page and texts. That row is not in `account.csv`: it goes to `editor/pause-old-ads.csv` (see below). A live video or carousel ad gets no row and keeps serving, because the file cannot write that ad type, and `report.md` lists it under Changes. The type labels other than image are unverified |
| Performance Max | `Performance Max` | One asset group row per asset group |

The Search ad row is built from the ad group's responsive search ad merged with the brand kit when there is one.

With `mads optimize --only-group`, a campaign that is in the run only for some groups gets no campaign row, no campaign negative row, no campaign `Location` row and no `Campaign Status` on any row. The rows of its scoped groups (the group, keywords, ad-group negatives, ads, `Paused` rows for replaced ads) are written as for any kept campaign, and an enabled group of the campaign outside the scope is not paused. A Demand Gen `Location` is a row of its group, so it stays. With `--only-campaign` a campaign of the scope is written whole, and the campaigns outside it get no row.

## Campaign row

| Column | Value |
|---|---|
| `Campaign Status` | See [Status of a row](#status-of-a-row) |
| `Budget` | Daily budget, money format above |
| `Budget type` | `Daily` |
| `EU political ads` | `Has EU political ads` when `export.eu_political_ads` is true, else `Doesn't have EU political ads` |
| `Bid Strategy Type` | `Manual CPC`, `Maximize clicks` or `Maximize conversions`. Left empty when the live account's strategy differs from the plan, so an optimize run keeps it |
| `Max CPC Bid Limit` | The `max_cpc` cap of a Search campaign on `maximize_clicks`. The column exists only when some campaign has a cap, after the other columns, and is left empty with `Bid Strategy Type` when the live strategy differs from the plan. The column name is not verified against a real export |
| `Languages` | The part of `business.language` before the first `-`. Not written for Demand Gen, which targets language on its ad groups |
| `Networks` | `Google search` for Search only |
| `Final URL suffix` | `export.url_suffix` with `{mads_campaign}` replaced by the campaign slug. Written for Search, Demand Gen and Performance Max, not for App |
| `Location` | One row per entry of `business.locations`, with `Status` `Enabled`. On the campaign, except Demand Gen, which gets one row per ad group |

Bidding is `manual_cpc` on every Search campaign, or `maximize_clicks` with an optional cap. Maximize conversions on Search is not accepted.

## App campaign columns

| Column | Value |
|---|---|
| `App campaign store` | `Google Play` or `iTunes` |
| `App campaign package name` | The app id |
| `Campaign optimization` | `Installs`, or `In-app actions` for an in-app action goal |
| `Conversion action` | The app's conversion action, in-app goal only |
| `Target CPA` | `budget.target_cpa_in_app`, written only when set |

An App campaign without a matching app in `business.toml` gets none of these.

## Ad group row

| Column | Value |
|---|---|
| `Ad Group Status` | `Enabled` |
| `Max CPC` | The ad group's default CPC for Search on `manual_cpc`, `0.01` for Search on `maximize_clicks`, App and Demand Gen. Keyword rows never carry a bid |
| `Max CPM`, `Target CPV`, `Target CPM` | `0.01`. Editor fills this when a bid does not apply, and warns "the ad group has no bids" without it |
| `Ad Group Type` | `Standard` |
| `Languages` | Demand Gen only, same value as above |

Positive keyword rows set `Criterion Type` to `Phrase` or `Exact`. Campaign negatives are written once per Search campaign, with `Ad Group` empty and `Criterion Type` `Campaign Negative Phrase` or `Campaign Negative Exact`. Ad-group negatives keep `Negative Phrase` or `Negative Exact` and the Ad Group filled. Their `Status` is `Enabled`. Campaign negatives are not copied onto every ad group: that form has been imported as a positive Phrase keyword.

## Asset group row

Performance Max only. It sets `Asset Group`, `Asset Group Status` `Enabled`, `Final URL`, `Business name`, `Headline` numbered from 1, `Long headline` numbered from 1 and `Description` numbered from 1.

Demand Gen ads also set `Final URL` and `Business name`. App ads set neither.

## Status of a row

`Campaign Status` follows these rules.

| Case | Value |
|---|---|
| Campaign the live account does not have | `export.status`, default `Paused` |
| Campaign the plan keeps that the account has Enabled or Paused | `Enabled` |
| Any other status in the account | `export.status` |

A paused live campaign the plan keeps comes back `Enabled`. The plan leaves out what should stay off, so a kept campaign is one worth the money. Ad groups, keywords, ads and asset groups of the plan are `Enabled`, except a keyword the keywords report shows as paused (same ad group, text and match type, and no enabled row for it): it is written `Paused`, so the import does not turn it back on. A keyword the base run exported that the keywords report does not list at all in that ad group (any status) was never imported: it gets no row in `account.csv`, `bulk/4-keywords.csv` or the drive-folders keyword rows, and `report.md` counts them with a few examples. A keyword new in the plan is written as usual.

## Rows added by an optimize run

Editor never deletes on import, so a missing row would leave the old entity serving. `mads optimize` adds rows with status `Paused` for what the live account has and the new plan dropped.

| What | Row |
|---|---|
| Campaign dropped | Campaign row with `Campaign Status` `Paused` |
| Ad group dropped | Ad group row with `Ad Group Status` `Paused` |
| Enabled ad group the run does not know | The same, found from the ad group report. It covers a stray group an older import left in a kept campaign |
| Keyword dropped | Keyword row with `Status` `Paused` |
| Asset group of a Performance Max campaign dropped | Asset group row with `Asset Group Status` `Paused` |
| Asset group of another kind dropped | Ad group row with `Ad Group Status` `Paused` |
| Responsive search ad replaced in a kept ad group, old ad ran texts rated Low or a trailing finding names it | Ad row with `Status` `Paused` that repeats the old ad: `Final URL`, `Headline 1` to `Headline 15`, `Description 1` to `Description 4`, `Path 1`, `Path 2` and the old pins. Editor has no key for an ad in an import file, so the old content is the key. |
| Responsive search ad replaced in a kept ad group, no finding, and the group has room for the new ad (it would hold at most three enabled ads) | The new ad as an `Enabled` ad row and nothing for the old ads. They serve with it for the 28 day test. A thin campaign has no findings, so it always gets this. With `guardrails.rewrite_only_on_findings` it gets nothing instead, like the row below. |
| Responsive search ad replaced in a kept group that already serves three ads, no finding, or in any group with `guardrails.rewrite_only_on_findings` | Nothing: no new ad row and no `Paused` row. The report says the rewrite was left out. Another serving ad that a `TrailingAd` names still gets its own `Paused` row. |
| A live ad that trails the best ad of its group and is not the ad the run exported | A `Paused` row for that ad, named by the content the Ads report gave. An ad is the exported one only when its texts, their pins and its final URL are all the same, so a copy of the texts on another page or with other pins is a live ad, and an exported ad that is already paused frees no room. If the plan also rewrote the ad, the new ad comes in when the group has room for it once that ad is paused. |
| App or Demand Gen ad replaced in a kept ad group | The `Paused` row, in `editor/pause-old-ads.csv`, not in `account.csv`: the old ad stays enabled until you import that file. It has the old headlines and descriptions. Demand Gen also repeats `Final URL` and `Business name`. Every enabled live ad of an App group in the Ads report gets a `Paused` row, and so does every enabled live image ad of a Demand Gen group. A Demand Gen video or carousel ad gets no row, and a group with only those live gets no `Paused` row at all. The file writes no new video ad. |
| App ad replaced in a kept ad group that converts, when texts rated Low are the only reason | Nothing: no new `App ad for installs` row and no `Paused` row. The ad group row stays. The report lists the Low texts to swap by hand. The same holds when the Assets report shows the live ad was changed in Google Ads since the base run: then the report asks for a fresh base run. |
| Campaign outside the run | Campaign row with `Campaign Status` `Paused`, only with `--pause-outside-run`, only for the enabled ones the run flagged, never a removed one |
| Campaign outside the run named by `--outside-budget` | Campaign row with `Budget` (two decimals) and `Budget type` `Daily`, and every other cell empty, so the import changes the budget only. No row when the new account has a campaign of that name. |

Keyword baseline:

- With a keywords report, it is the enabled keywords the report lists, of any match type, Broad included. A keyword the report shows as paused or removed gets no Paused row, so a paused keyword is never paused twice.
- Without one, it is the base run's keywords.

A dropped ad group hides its keywords, so pausing the group is enough.

An ad is replaced when the merged texts differ from what the base run exported, or when its `Final URL` differs. For Search, the merge includes the brand kit. A base run with no ad text has no ad to pause.

### Pin columns

A run with at least one pinned text adds these columns after the others: `Headline 1 position` to `Headline 15 position` and `Description 1 position` to `Description 4 position`. A pinned text writes its position (1 to 3 for headlines, 1 or 2 for descriptions) in its ad row. An unpinned text leaves the cell empty. A run with no pin keeps the header as it was.

These column names are our best knowledge of an Editor export. They were not checked against a real file. If Editor does not know them, it rejects the column on import and the pins do not apply, so check the preview.

Left alone, with no row:

- An ad that did not change gets no row. A change of pictures alone gets none either, since pictures are not in the file.
- A negative keyword the new run dropped stays in the account.
- Sitelinks, callouts and snippets are validated but not exported.

### The pause file

Editor takes no pictures and no logo from a CSV, so the new App or Demand Gen ad fails to post until you attach them by hand. If the old ad were paused in the same import, the group would be left with no serving ad. `mads optimize` writes those `Paused` rows to `editor/pause-old-ads.csv` instead. It has the same columns as `account.csv` and the same content matching rows. It exists only when a run replaces an App or Demand Gen ad and there is a live ad to pause, in the bulk layout. Import it after the new ad shows as posted with its pictures and no error mark, then check in Google Ads that the old ad is `Paused`. Every other row, including the `Paused` row of a Search ad, stays in `account.csv`.

A live Demand Gen video ad whose headlines and descriptions equal those of the live image ad that is paused is treated as built from it. Editor matches the pause by content, so it is likely paused with that image ad. This is unverified against a real import: check the video ad status in Google Ads after the second import.

## Next

- [Import into Google Ads Editor](../how-to/import-into-google-ads-editor.md)
- [Optimize a live account](../how-to/optimize-a-live-account.md)
- [Output files](output-files.md)
