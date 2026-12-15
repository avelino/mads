# Optimize a live account

Feed the Google Ads reports of a running account back to mads and get a new run that rebuilds the account from the numbers.

`mads optimize` never changes the run you pass it. It writes a new run directory with a new `google-ads/editor/account.csv` to import over the live account.

## Before you start

- A finished run that you imported into Google Ads. See [Import into Google Ads Editor](import-into-google-ads-editor.md).
- Enough data in the account. A campaign with under 14 days or under 100 clicks, and under 30 conversions, only gets structure fixes. See [Go live](go-live.md) for how long to wait and [How optimize decides](../explanation/how-optimize-decides.md) for the lines mads draws.
- The report CSVs in one folder. See [Export Google Ads reports](export-google-ads-reports.md).
- A provider that works. See [Choose a provider](choose-a-provider.md).
- The campaign and ad group names untouched. The name is what links a report row to the run.

## Steps

### 1. Pick the run to pass

Pass the run you imported last.

| Cycle | Run directory |
|---|---|
| First optimize | The `generate` run you imported. |
| Second optimize and every one after | The `optimize` run you imported last, not the original `generate` run. |

Drift compares the live account with what the run you pass exported. With the `generate` run in cycle 2, mads compares the account with a plan you replaced. An `optimize` run also keeps the account as it was before it ran, and that is how mads sees a campaign it dropped come back enabled. A `generate` run has no such record, so that check does nothing.

The run needs all its missions finished. Otherwise the command exits `1` and creates no run directory. Finish it first with `mads generate --resume <run-dir>` and the provider flags of the original run. See [Resume a run](resume-a-run.md).

### 2. Export the reports for the right dates

Export every report for the same date range and put the files in one folder. The folder holds only reports, and the file names do not matter.

- Cycle 1: from the day the account started serving to today.
- Cycle 2 and later: from the day you imported the last optimize run to today. Days before the import ran the older structure.

Reports with different dates are read, but mads warns and drops the cost hidden from search terms. The report kinds and their columns are in [Google Ads reports](../reference/google-ads-reports.md).

### 3. Run optimize

This step calls a model and spends your tokens. Every campaign mission runs again.

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --provider anthropic --model <model-id>
```

`<run-id>` is the run from step 1. Use the provider flags you use for `generate`. The new run lands in `out/`, or in the folder you pass with `--out`.

`optimize` starts from the input saved in the base run, not from `business.toml`. A key you changed in the file after that run does not reach it, unless you pass the file with `--business`, see below. These flags change the new run:

| Flag | What it does |
|---|---|
| `--daily-budget <n>` | New daily budget of the whole account. The plan splits it across campaigns. |
| `--app <STORE=ID>` | Replaces the apps. Repeat it for one app per store. |
| `--status <paused\|enabled>` | Status of campaigns that are not in the account yet. |
| `--target-cpa <n>` | The most you pay for one conversion. |
| `--target-cpi <n>` | The most you pay for one app install. |
| `--target-cps <n>` | The most you pay for one in-app action. |
| `--app-events <CSV>` | Your analytics counts, see step 4. |
| `--no-new-campaigns` | See step 5. |
| `--only-campaign`, `--only-group` | See step 5a. |
| `--pause-outside-run` | See step 5b. |
| `--outside-budget <campaign>=<amount>` | A new daily budget for a campaign outside the run, see step 6. |
| `--guardrails <TOML>` | The limits of step 6. |
| `--business <TOML>` | A newer `business.toml`, see below. |

The full list and the rules for each value are in the [CLI reference](../reference/cli.md#mads-optimize).

To use a `business.toml` you edited after the base run, pass it:

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --business business.toml --provider anthropic --model <model-id>
```

The file is loaded like `mads generate` loads it, with its catalog, strategy and logo read next to it. It is the input of the new run. The account of the base run is still the baseline, so the plan still compares with what you exported. A flag such as `--daily-budget` wins over the same key in the file. A file with no `[guardrails]` keeps the guardrails of the base run, and `--guardrails` replaces the ones in the file. A file that is not valid exits `2` before a run directory exists.

A campaign that is already in the account and that the plan keeps comes out enabled, even when it is paused there. A new campaign follows `--status`, or the `export.status` of the base run.

### 4. Judge App campaigns by in-app actions (optional)

An install is not always the result you pay for. Export the daily counts from your own analytics and pass them with a target for one in-app action.

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --app-events perf/app-events.csv --target-cps 12 --provider anthropic --model <model-id>
```

Keep the file out of the reports folder. mads would list it there as skipped. It needs four columns, in any order and any letter case.

| Column | Value |
|---|---|
| `date` | `YYYY-MM-DD`. A timestamp that starts with the date works too. |
| `store` | `google_play` or `app_store`. |
| `installs` | Installs your app counted that day for that store. |
| `in_app_actions` | In-app actions, such as sign-ups, counted that day for that store. |

```text
date,store,installs,in_app_actions
2026-10-03,google_play,120,9
2026-10-03,app_store,80,4
```

A comma, a semicolon or a tab separates the columns. Numbers can be `1020`, `1,020`, `1.020`, `1,020.50` or `1.020,50`. A missing column, an unknown store, or a date or number mads cannot read stops the run before it creates a directory. The message names the line and the command exits `1`.

mads sums the rows inside the date range of the reports, per store. Two App campaigns of one store carry the same numbers, because the file does not say which campaign an install came from. To make an app optimize for an in-app action in the import, set `optimize_for` and `conversion_action` on the app. See [business.toml](../reference/business-toml.md). How the numbers are used is in [How optimize decides](../explanation/how-optimize-decides.md#judging-app-campaigns-by-in-app-actions).

### 5. Change only the campaigns that run (optional)

By default the plan may add a campaign and spend what is left of `budget.daily` on it. With `--no-new-campaigns` the plan changes only campaigns the account already has: a new one is refused (`E45`), and the budget left under `budget.daily` stays unused. Use it when the budgets are locked and you do not want a campaign to appear.

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --no-new-campaigns --provider anthropic --model <model-id>
```

The mode is kept in the run, so `--resume` keeps it, and `report.md` says the run ran in it. A later `mads optimize` made from this run does not inherit it: pass the flag again.

### 5a. Change only one ad group (optional)

`--no-new-campaigns` limits the plan to existing campaigns, not to a part of them. To touch one group and leave the rest of the account out of every file, name it with `--only-group`, as `Group` or `Campaign / Group`. A name in two campaigns is refused and the error lists the forms to use. `--only-campaign` does the same for whole campaigns. Both repeat.

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --only-group "Discover wines" --provider anthropic --model <model-id>
```

The campaigns and groups outside the scope are outside the run: no keyword, negative, ad or `Paused` row, and no campaign row for a campaign kept only for its group. The plan keeps that campaign's budget, kind and bid strategy (`E47`), and the budget left under `budget.daily` stays unused. `--outside-budget` and `--pause-outside-run` still work, and are the only way a campaign outside the scope gets a row. `--only-group` needs the Editor file, so it is refused with `--layout drive-folders`. The refusal also covers a group scope inherited from the base run (with an explicit `--layout drive-folders` or the layout saved in the base run), and it happens before `prepare` and any mission, so no run directory is created. The scope is kept in the run and a later `mads optimize` made from it inherits it, unless you pass a new `--only-*` flag, which can only narrow it (to widen it, make a base run without the scope).

### 5b. Pause spend outside the run (optional)

An older campaign that nobody planned can spend a large part of the account and convert nothing. By default mads leaves campaigns outside the run alone. With `--pause-outside-run` it writes a `Paused` row for each enabled one it flagged.

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --pause-outside-run --provider anthropic --model <model-id>
```

Read the finding in the terminal before you import. The rule that flags a campaign is in [How optimize decides](../explanation/how-optimize-decides.md#spend-outside-the-run).

### 6. Set account guardrails (optional)

The plan splits the budget and picks the pages, and a prompt alone does not hold it to your limits. Guardrails do: the plan is refused when it crosses one and has to change. Put a `[guardrails]` table in `business.toml`, or in any TOML file, and pass it.

```toml
[guardrails]
max_account_daily = 120.00
no_budget_increase = ["App installs"]
lock_budget = ["Brand"]
lock_final_urls = true
final_url_allow = ["https://example.com/app"]
lock_networks = true
rewrite_only_on_findings = true

[guardrails.final_url_set]
"Brand / Downloads" = "https://example.com/app"
```

```bash
mads optimize out/<run-id> --reports perf/2026-11-03 --guardrails guardrails.toml --provider anthropic --model <model-id>
```

- `max_account_daily` caps the whole account, the enabled campaigns outside the run included. A raise that would go over it is refused (`E41`), even for a campaign that lost impression share to budget. When `budget.daily` and the campaigns outside the run already pass the cap, `optimize` exits `1` before it creates a run and says which `--daily-budget` fits, or that `--pause-outside-run` frees the money. A campaign outside the run that is enabled and has no budget in the reports cannot be counted. With a cap set, `optimize` exits `1` and names it: export a campaigns report with the budget column, or pass `--pause-outside-run` or `--outside-budget`. With a cap set and no campaigns report in the folder, `optimize` also exits `1`: export the Campaigns report, or Campaigns by day, with the budget column. A plan campaign with the same name as a campaign outside the run counts once.
- `--outside-budget "<campaign>=<amount>"` is for a campaign outside the run that the advertiser wants to keep, at a lower budget than it has. `E41` and the check before the run count that amount in place of the live one, and the import writes only a `Budget` row for the campaign (see [Editor file](../reference/editor-file.md)), so its status, keywords and ads stay. Use it instead of a low `--daily-budget` when the cap is tight because one outside campaign spends more than you want: the money it frees goes to the plan. The flag can be repeated, and the name must be a campaign of the reports that is enabled or has no status. A campaign in `lock_budget` is refused with exit `1`: the lock holds its budget, so the flag cannot change it. Flags are not remembered between cycles, so pass it again.
- `no_budget_increase` names the campaigns that never get a higher daily budget than they run with (`E42`).
- `lock_budget` names the campaigns that keep exactly the daily budget they run with, up or down (`E44`). The lock wins over `no_budget_increase` and over the `E27` limit for the same campaign, when its budget is known. To move a campaign to a value and hold it there, write a table: `lock_budget = { "Brand" = 18.50 }`. The plan then gives that campaign 18.50 (a cut or a raise), even when no report knows its live budget.
- `lock_final_urls` means the optimizer never rewrites a final URL. New and replacement ads keep the URL its live ads use, and a plan that names another page is refused (`E43`). This holds too for a campaign outside the run that the plan takes over, when the Ads report shows its ads.
- `final_url_allow` lists the pages a locked group may move to. A group that runs may leave its page for one of them, and no other. Without `lock_final_urls` the list does nothing. The page still has to be one the site allows (`E07`). A Demand Gen asset group that moves gets a new ad on the new page and its old ad is paused. A Search group that moves is a rewrite like any other, so it follows the rules of step 8.
- `final_url_set` forces a group onto a page. Name it as `Campaign / Group`, or name a campaign to cover all its groups. A plan that leaves it on another page is refused (`E46`), even when `lock_final_urls` would keep it there and the page is not in `final_url_allow`.
- `lock_networks` keeps Search campaigns on Google search, without Search Partners or Display.
- `rewrite_only_on_findings` adds a new Search ad only for a finding. Without it, a rewrite with no finding runs as a test (see [Optimize the ads](#8-optimize-the-ads)). With it, that rewrite is left out of the files in every group and the next run starts from the ad that serves.

Pick `max_account_daily` for a ceiling on the whole account, `no_budget_increase` for a campaign that may shrink but not grow, and `lock_budget` for one whose budget is set elsewhere, such as a contract or another team. Locked budgets count in `budget.daily` and in the cap, and the plan still sums to `budget.daily`. When `budget.daily` cannot hold the locked budgets plus at least 1.00 for every other campaign, no plan passes. Pass a higher `--daily-budget`, or take the campaign off the list.

The file replaces the guardrails of the base run. It must have the `[guardrails]` table: without it, or with a typo such as `[guardrail]`, `optimize` exits `2` with `no [guardrails] table`. An empty `[guardrails]` table is valid and means no limits. Without `--guardrails` the base run's stay, and they are the ones `business.toml` had when it generated that run. The keys are in the [business.toml reference](../reference/business-toml.md#guardrails).

### 7. Read what the reports told mads

Before any mission starts, `optimize` prints what it read to stderr. Read it. A wrong date range or a skipped file shows up here, before the tokens are spent.

Example run (replay provider, no model was called). It ran with `--skip-url-check` and `--pause-outside-run`.

```text
reports: 8 read (2026-10-13 to 2026-11-02, 21 days)
not in this run: Vinellu - Search antiga
too little data, structure only: Vinellu - Rotulos, Vinellu - App de vinhos
stalled, no ads or no impression for 7 days, no more budget: Vinellu - Marca
budget unspent every day: 41.23
enabled outside this run and spending without conversions while the account converts, money the plan does not manage: Vinellu - Search antiga (47.21% of the account cost, 241 clicks)
paused by the import (--pause-outside-run): Vinellu - Search antiga
conversion actions of Vinellu - Rotulos: Cadastro concluído (6), Clique em baixar o app (1)
conversion actions of Vinellu - App de vinhos: Cadastro concluído (2), Clique em baixar o app (1)
networks of Vinellu - Rotulos: search 92% of cost, 100% of conversions, CTR 2.1%; search partners 8% of cost, 0% of conversions, CTR 1.33%
networks of Vinellu - App de vinhos: search 92% of cost, 100% of conversions, CTR 5.16%; search partners 8% of cost, 0% of conversions, CTR 3%
drift since the last run (changed outside mads (by hand or by auto-applied recommendations)):
  Vinellu - App de vinhos: daily budget is 67% higher than the last run exported
  Vinellu - App de vinhos: bids with `Maximizar cliques`, the last run exported Manual CPC
  the daily budgets of the enabled campaigns add up to 136% of the daily budget of this run
```

The line `reports: 8 read (...)` is the date range. The drift lines are what changed in the account since the base run exported it. The reports cannot tell whether a person or an auto-applied recommendation did it. A line like `<campaign> / <group>: <ad type> runs on <live page>, the last run exported <exported page>` means an enabled ad of that group is on another page than the exported one. That live ad is what runs, so the pauses of the import target it.

After those lines come the ad findings, one per line. A line like `<campaign> / <group>: ad <id> trails the best ad on conversion rate, 5% against 10%` names an ad to rewrite. mads names an ad only when the numbers say it trails:

- The ad is enabled, has impressions and has at least 100 clicks. Fewer clicks and the rate moves by whole points with one click.
- The best ad of its group has at least 100 clicks too. A group with one such ad gets no finding.
- Conversion rate is compared first, over the two ads together at least 10 conversions. The ad trails when its rate is 30 percent or more below the best ad's rate. Below 10 conversions, one sale flips the result.
- Click-through rate is compared when conversion rate does not name the ad. The same 30 percent applies.
- An ad gets one finding, and the conversion rate one wins.

Ad strength is not read. It is Google's grade of how the ad is built, not a result. Average and Good ads convert at the same order of rate, so a Poor or Average ad with good numbers stays. A campaign with little data gets no ad findings.

With `--business`, the summary also has a `business file:` line and the keys that changed. `report.md` repeats them in a `Business file` section, so you can check that the file you passed is the one you meant.

If you see `error: no Google Ads report in <dir>`, the folder has no CSV mads knows. See [Exit codes and errors](../reference/exit-codes-and-errors.md).

### 8. Optimize the ads

`optimize` rewrites ads too, not only campaigns. It needs the Assets report and, for Search, the Ads report. See [Export Google Ads reports](export-google-ads-reports.md).

What it does with them.

- It replaces the texts Google rates Low after they ran, in Search ads, image campaigns and App campaigns. The worst text goes and the rest stays.
- It rewrites a Search ad that trails the best ad of its group on a measured rate (see step 7). Ad strength is never a reason.
- It keeps the texts Google rates Best or Good, or that converted. A new ad that drops one gets it back, with warning `W16`.
- It holds a proven winner in the position it showed, within three limits. A new pin needs 100 clicks and 10 conversions on that text (`E48`). At most 2 headline positions and 1 description position are pinned, so Google still tests combinations (`E38`). Position 1 takes a headline with the main keyword only: a winner without it goes to position 2 (`E36`). A pin the live ad already has keeps going, moved or dropped the same way when it breaks a limit.
- It leaves texts rated Learning or Pending alone. They have no verdict yet.
- A campaign with little data gets no ad findings.
- A Search rewrite runs as a test. The new ad comes in enabled next to the old one and both serve for 28 days, so a weak guess does not cost you a working ad. The file pauses an ad only for a finding: the old Search ad when it ran texts Google rates Low or trails the best ad of its group, and any other live ad that trails it. When the group already serves three ads and no ad has a finding, the new ad is left out of the files and nothing is paused, because Google allows three enabled ads in a group. The report says so in one line. With `rewrite_only_on_findings` the new ad is left out in every group that has no finding, not only in a full one, and there is no test.
- An App ad group that converts (10 conversions or more in the reports, in a campaign with enough data) and whose only reason to rewrite is texts rated Low keeps its ad. The file has no new ad and no `Paused` row, and the report lists the Low texts so you swap them by hand in Google Ads. The ad group converts according to its ad group report, or else its ads report. With neither, the swap below happens. The agent of the asset group keeps the ad by sending its texts back exactly as they ran, which `E40` lets through because nothing changes. If you already swapped those texts in Google Ads and the Assets report shows it, the import leaves the ad alone too, and the report says the ad changed since the last run: start the next run from a fresh base run, or edit the ad by hand.
- Any other App or Demand Gen ad whose texts change still replaces the old one: the file pauses it. Running those as a test is follow-up work.

See the [Editor file](../reference/editor-file.md#rows-added-by-an-optimize-run).

The terminal prints one line per finding, for example `Vinellu - Catalogo / alamos: replace the assets rated Low: alamos`. The rules and codes (`E36`, `E38`, `E39`, `E40`, `E48`, `W16`) are in [Validation rules](../reference/validation-rules.md).

### 9. Read the Changes section

Open `report.md` in the new run and read `Changes` before you import. It lists, per campaign, what differs from the account that ran. The other sections are in [report.md](../reference/report-md.md).

Example run (replay provider, no model was called). A slice of the second cycle.

```markdown
## Changes

Compared with the account that ran. Each campaign rationale and CPC reason is in Budget and bids.

**Vinellu - Marca** is paused in Google Ads and comes enabled

- daily budget 5,00 to 4,00

**Vinellu - Rotulos**

- daily budget 32,00 to 38,00
- rotulo-alamos: keywords added `alamos malbec é bom` (exact)
- new ad group rotulo-norton
- ad group rotulo-trapiche dropped, paused by the import
```

A group that moved to another page has a line such as `rotulo-alamos: final URL https://vinellu.com/ to https://vinellu.com/app`.

Two things to look for.

- A plan that did nothing. The plan mission can finish on the account copied from the base run, with the live budgets, even when its `set_account_plan` call was refused. This happens with `E25`, when the plan drops an ad group that had impressions and the campaign rationale has no `Drop <group>: <reason>` line. The run still exits `0`. If every campaign reads `no change` or only shows budget moves, the plan was not applied. Open `transcripts/plan.jsonl` in the run directory to see the refusal, then run `optimize` again.
- Rows you did not expect. A dropped campaign, ad group or keyword comes as a `Paused` row. A campaign the plan keeps comes enabled. What each row does is in [Google Ads Editor file](../reference/editor-file.md#rows-added-by-an-optimize-run).

### 10. Import the new Editor file

Import `google-ads/editor/account.csv` from the new run with Google Ads Editor. See [Import into Google Ads Editor](import-into-google-ads-editor.md).

Do not upload the files in `google-ads/bulk/`, on the web or in Editor. They would add every Search campaign a second time.

Two things stay as they are after the import, so check them in the Editor preview.

- A responsive search ad with new texts comes in enabled next to the old one, and the old one stays enabled. With `rewrite_only_on_findings` it comes in only for a finding. After 28 days compare the two in Google Ads and pause the weaker by hand. Mads cannot see when a test began, so it does not end one for you. When the old ad ran texts Google rates Low, the file also carries a `Paused` row for it. Editor has no key for an ad in an import file, so the row names the old ad by its content. Check in the preview that this old ad shows as paused.
- An App or Demand Gen ad with new texts comes with a `Paused` row for the old ad in `editor/pause-old-ads.csv`, a second file you import after the new ad posts with its pictures (on Demand Gen, the live image ads only, a video or carousel ad keeps serving, but a video ad built from the image ad, with the same texts, is likely paused with it, so check it), except an App ad that converts and only has Low texts: it stays as it is and the report lists the texts to swap by hand.
- A negative keyword the new run dropped stays in Google Ads. Remove it by hand.

With `--layout drive-folders`, `optimize` writes the ads automation package instead of the Editor file. See [Use the automation package](use-the-automation-package.md).

## Check it worked

- The command exits `0` and the last line reads `done (exit 0)`.
- `report.md` has the line ``> Ready to import. Review the files in `google-ads/` before uploading.``
- `Changes` lists what you expect, campaign by campaign.
- After the import, Editor shows the campaigns the run dropped as paused, and the ads the run replaced.

Example run (replay provider, no model was called). The last line of the second cycle.

```text
10:21:18 [run] done (exit 0): 235000 in, 27200 out tokens, cost n/a, 4 missions finished
```

## Next

- [Export Google Ads reports](export-google-ads-reports.md)
- [How optimize decides](../explanation/how-optimize-decides.md)
- [Safe on a live account](../explanation/safe-on-a-live-account.md)
