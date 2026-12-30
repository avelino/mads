# CLI

Look up any `mads` command, flag, default or environment variable without reading a guide.

The tables match `mads --help` and `mads <command> --help` of the current build.

```text
mads [OPTIONS] <COMMAND>
```

| Command | What it does | Exit codes |
|---|---|---|
| [`init`](#mads-init) | Reads a website with an agent and drafts `business.toml`, `catalog.csv` and `research.md` for review. | `0`, `1`, `2` |
| [`generate`](#mads-generate) | Builds the account from `business.toml` and writes a run directory. | `0`, `1`, `2`, `3` |
| [`optimize`](#mads-optimize) | Starts a new run from a finished one and the Google Ads reports of its live account. | `0`, `1`, `2`, `3` |
| [`gaps`](#mads-gaps) | Lists the catalog products people search for that no keyword of the live account reaches. A model judges search intent unless `--skip-intent`. | `0`, `1`, `2` |
| [`export`](#mads-export) | Validates and exports a finished run again, without calling any model. | `0`, `1`, `3` |
| [`providers`](#mads-providers) | Lists the providers and whether each one is ready. | `0` |
| `help` | Prints help for the program or a subcommand. | |

A flag that clap rejects (unknown flag, missing required flag, bad value) exits `2` on every command. The meaning of each code is in [Exit codes and errors](exit-codes-and-errors.md).

## Global options

They work before or after the subcommand.

| Flag | Env | Default | Description |
|---|---|---|---|
| `--format <FORMAT>` | `MADS_FORMAT` | `auto` | One of `auto`, `pretty`, `plain`, `json`, `github`. |
| `-v`, `--verbose` | | `warn` | `-v` logs at `info`, `-vv` at `debug`, to stderr. `RUST_LOG` overrides it. |
| `-h`, `--help` | | | Prints help. |
| `-V`, `--version` | | | Prints the version. |

### Output formats

| Format | Output |
|---|---|
| `auto` | `github` when `GITHUB_ACTIONS` is `true`, else `pretty` when stdout is a terminal, else `plain`. |
| `pretty` | One spinner per running mission with its last tool summary. Step, validation and URL lines print above the spinners. Agent text and token usage are not shown. |
| `plain` | One `HH:MM:SS [mission] message` line per event. Agent text is cut to 200 characters on one line. Validation prints at most 20 issues per list, then `and N more errors` or `and N more warnings`. |
| `json` | One event per line on stdout and nothing else. The line format is in [Output files](output-files.md). |
| `github` | `plain`, plus a `::error` or `::warning` annotation per validation issue, plus `report.md` appended to the file named by `GITHUB_STEP_SUMMARY` when the run finishes. |

Every format also appends each event to `events.ndjson` in the run directory. Progress and events go to stdout. Logs from `tracing` go to stderr.

## mads init

```text
mads init [OPTIONS] --from-url <FROM_URL> --daily-budget <DAILY_BUDGET> --currency <CURRENCY>
```

An agent studies the business and writes the draft files. To use it, see [Draft the files from your site](../how-to/draft-from-your-site.md).

| Flag | Default | Description |
|---|---|---|
| `--from-url <FROM_URL>` | | Website to read. Required. Must be an absolute `http` or `https` URL. The agent only requests pages on this host. |
| `--daily-budget <DAILY_BUDGET>` | | Daily budget in the account currency. Required. Greater than 0, at most 2 decimals. |
| `--currency <CURRENCY>` | | ISO 4217 code, 3 uppercase letters. Required. |
| `--out-dir <OUT_DIR>` | `.` | Where the files are written. |
| `--catalog-limit <CATALOG_LIMIT>` | `50` | Catalog items the agent may add. |
| `--force` | off | Overwrite existing files. Without it, existing files exit `2`. |
| `--no-web-search` | off | Keep the agent off the web. Agent CLIs search the web by default. API providers never do. |
| `--focus` | off | Advertise only the offer of `--from-url` (a route, a product line), not the whole business. |
| `--strategy <STRATEGY>` | | `visibility`, `profitability`, `need`, or a path to a strategy `.md` file. A value that contains `/` or ends in `.md` is read as a file and its name is the file stem. Any other value exits `2`. |
| `--product <URL>` | | Product page to push, on the same site as `--from-url`. Repeat for more. Replaces the products of the strategy. Needs `--strategy`. |
| `--top <TOP>` | | How many products the agent picks when no `--product` is given. Replaces the top of the strategy. Needs `--strategy`. |

It also takes the [agent flags](#agent-flags). When `--plan-model` is set, init uses it in place of `--model`. It has no run directory flags and no image flags.

Files init writes in `--out-dir`:

| File | When |
|---|---|
| `business.toml` | Always. |
| `research.md` | When the agent wrote research notes. |
| `catalog.csv` | When the agent added items. |
| `brand/logo.png` | When it found a logo on the site. |
| `DESIGN.md` | When it found brand colors or the agent described the design. |
| `STRATEGY.md` | With `--strategy`. |
| `.mads/transcripts/` | Always. Holds the agent transcript. |

`MADS_ALLOW_PRIVATE_HOSTS` set to any non-empty value lets init read loopback and private hosts. It exists for local development.

## mads generate

```text
mads generate [OPTIONS] [BUSINESS]
```

Builds the account and writes a run directory under `--out`. To use it, see [Review a run](../how-to/review-a-run.md).

| Argument or flag | Env | Default | Description |
|---|---|---|---|
| `[BUSINESS]` | | | Path to `business.toml`. Required unless `--resume` is given. |
| `--resume <RESUME>` | | | Run directory to resume. Only the missions that are not finished run again. The input comes from the run's `workspace.json`, not from a `business.toml`. |
| `--alongside <ALONGSIDE>` | | | Folder with the Google Ads reports of a live account. With it the run builds only the products approved in `--gaps`, in new Search campaigns, and writes no row for a campaign that already runs. Needs `[BUSINESS]`, `--gaps` and `--daily-budget`. Not with `--resume`. See [Build next to a live account](#build-next-to-a-live-account). |
| `--gaps <GAPS>` | | | `gaps.toml` written by [`mads gaps`](#mads-gaps), with `approved = true` on the products to build. Only with `--alongside`. |
| `--daily-budget <DAILY_BUDGET>` | | | Daily budget of the new campaigns of `--alongside`, in the account currency. The live campaigns keep theirs. Only with `--alongside`. |
| `--status <STATUS>` | | `paused` | Status of the new campaigns of `--alongside`: `paused` or `enabled`. `export.status` of `business.toml` is not read. Only with `--alongside`. |

Run flags, shared with `optimize`:

| Flag | Env | Default | Description |
|---|---|---|---|
| `--out <OUT>` | | `out` | Directory where run directories are created. |
| `--parallel <PARALLEL>` | | `4` | Campaign missions that run at the same time. |
| `--skip-url-check` | | off | Do not request the final and sitelink URLs. |
| `--max-ad-groups <MAX_AD_GROUPS>` | | `50` | Ad groups allowed in the whole account. |
| `--image-provider <IMAGE_PROVIDER>` | `MADS_IMAGE_PROVIDER` | `auto` | Image model for Performance Max and Demand Gen. One of `auto`, `gemini`, `openai`, `none`. A hidden `solid` value exists for tests. Any other name exits `2`. |
| `--image-model <IMAGE_MODEL>` | `MADS_IMAGE_MODEL` | provider default | Image model name. The defaults are `gemini-2.5-flash-image` for `gemini` and `gpt-image-2` for `openai`. |
| `--max-images <MAX_IMAGES>` | | `40` | New pictures allowed in one run. |
| `--layout <LAYOUT>` | | see below | File set to write. `bulk` or `drive-folders`. |

`--image-provider auto` picks `gemini` when `GEMINI_API_KEY` is set, then `openai` when `OPENAI_API_KEY` is set, else no image model. A named provider without its key exits `2`. A run whose `campaigns.formats` asks for pictures and has no image model exits `2` before the run directory exists. `mads optimize` exits `2` only for a format whose kind the base run has no campaign of. For a kind it has, the pictures of the base run are reused. A picture that is missing is still noted, and is `E20` at export when it is required.

`--layout` values:

| Value | Files |
|---|---|
| `bulk` | Files 1 to 5 in `google-ads/bulk/` plus `google-ads/editor/account.csv`. See [Bulk upload format](bulk-upload-format.md) and [Google Ads Editor file](editor-file.md). |
| `drive-folders` | The ads automation package in `google-ads/automation/`. See [Ads automation package](automation-package.md). |

Without `--layout`, `generate` writes `bulk`, and `--resume` writes the layout saved in the run's `run.json`.

### Build next to a live account

`--alongside` reads the reports folder like [`mads optimize`](#mads-optimize) and needs its campaigns report, exported with paused and removed campaigns too. Every campaign in the reports is outside the run: no file gets a row for it, and `guardrails.max_account_daily` counts what it spends next to `--daily-budget`.

The campaigns come from `gaps.toml`, not from a model. Each `[[campaign]]` with at least one approved product becomes one Search campaign with its name, `maximize_clicks` with no cap and the campaign negatives of `business.toml`. Each approved product becomes one ad group on its catalog page, with the product's `keywords` in its theme for the campaign agent. Those `keywords` (the real searches no live keyword reaches) are kept as phrase keywords of the group, once each with accents ignored (`carmenere` and `carménère` are one search, the first spelling kept): every `upsert_ad_group` adds the ones the agent did not write, so `--resume` and `mads export` keep them too (they are saved in `workspace.json`). The up to 5 of them with the most clicks in the search terms report (`EXACT_TWINS`, a search's clicks counted with accents ignored, `gaps.toml` order on a tie, none without clicks) are kept as exact keywords the same way. A seed the live account already serves as exact is skipped for the next one. Each campaign gets the 1.00 a campaign needs at least (`E06`), then the rest of `--daily-budget` is split by the number of products, the remainder to the first campaign, so the budgets sum to the flag exactly. `[focus]` is refused, and `[app]` and `[campaigns] formats` are ignored: the run is Search only.

The plan mission only writes the brand kit (`set_account_plan` returns `FIXED`). Then one mission per campaign writes keywords and ads, as in a normal run, with a prompt section of its own (`prompts/campaign-alongside.md`): the campaign is new next to a live account the run never touches, the guaranteed keywords need variations around them, ads name the product and the modifier its searches carry (taken from those searches, never one they lack), the `avoid` and restricted category rules of `business.toml` win over a search, and `E52` refuses a keyword that serves with the same text (accents ignored) and match type in a live campaign. The serving phrase and exact keywords of the live campaigns that share a word with an approved product's name, aliases or `gaps.toml` keywords are kept in `workspace.json` for that check, not every live keyword. Every later `mads optimize` reads them again from its reports with the same words: the words of the `gaps.toml` keywords are inherited (`seed_words`), the keywords themselves are not. Without a keywords report there is nothing to check: `generate` prints `warning: no keywords report: E52 could not check the keywords of the live campaigns`, and so does every later `mads optimize` of the run without one.

The report adds three sections: the searches of each approved product in every campaign before the run (clicks, impressions, CTR, cost, conversions and the reports' period, kept as the baseline), a checklist before enabling (conversion goals, locations, languages and networks as the live campaigns, AI Max off, judge after 14 days or 2 to 3 conversion cycles) and the `live_negative` of `gaps.toml` for the approved products, to add by hand after the new campaigns have run a few days (never exported). See [report.md](report-md.md).

Before the run directory exists, `generate` exits `2` when `gaps.toml` approves no product, approves one the catalog does not have or approves one twice, gives an approved product another url than the catalog (the catalog wins: rerun `mads gaps`), gives it a keyword the keyword rules refuse (`E01`, `E02`, `E08`, `E09` against a required or campaign negative, `E50`) or more than 20 keywords, gives it a keyword that serves as phrase in a live campaign, accents ignored (`E52`), has two campaign names with the same slug (letters and digits, such as `Gaps: malbec` and `Gaps - malbec`) or a name with no letter or digit, names a campaign the account has (`E51`), approves more than 5 campaigns or more products than `--max-ad-groups`, `--daily-budget` cannot give each campaign 1.00, or `--layout drive-folders` is given (the package cannot carry `maximize_clicks`, `E17`). With `guardrails.max_account_daily` it also exits `2` when `--daily-budget` plus what the enabled live campaigns spend is over the cap (lower `--daily-budget`), when the live campaigns alone reach the cap (raise it), or when a live campaign that is enabled or has no status has no budget in the campaigns report (export it with the Budget column). `--pause-outside-run` and `--outside-budget` are not flags of `generate`: this mode never changes a live campaign.

The report says to import the new campaigns with Google Ads Editor: `maximize_clicks` has no verified web bulk template (`W18`), so `bulk/` has no file for them. When a campaign of such a run is in `bulk/`, the report offers both ways and says to pick one.

The run is a base for `mads optimize` like any other. Its later runs keep `E51`: a plan campaign may not take the name of a live campaign that is not one of the run's own. They keep `E52` too, with the live keywords read again from their own reports and the run's campaigns (`own_campaigns`, every campaign the run has had) left out. A renamed campaign keeps its old name in that list, so if the old one still runs in Google Ads, E52 does not check against it. Their report compares the searches of the products with the baseline: whether the new campaigns added demand or moved it from the live ones. They also refuse `--pause-outside-run` and `--outside-budget` with exit `2` before a run directory exists: both write rows for live campaigns, and this mode never touches one.

### Agent flags

`init`, `generate` and `optimize` take these. Provider names and models are in [Providers](providers.md). The limits are in [Run limits](limits.md).

| Flag | Env | Default | Description |
|---|---|---|---|
| `--provider <PROVIDER>` | `MADS_PROVIDER` | none | `anthropic`, `openai`, `gemini`, `openrouter`, `groq`, `deepseek`, `xai`, `ollama`, `openai-compat`, `claude-cli`, `codex-cli` or `gemini-cli`. Required. Without it the command exits `2`. |
| `--model <MODEL>` | `MADS_MODEL` | none | Model id. Required for API providers. Optional for the agent CLIs. |
| `--plan-model <PLAN_MODEL>` | `MADS_PLAN_MODEL` | the value of `--model` | Model for the plan mission only. |
| `--base-url <BASE_URL>` | `MADS_BASE_URL` | none | Endpoint for `openai-compat`. Required there. |
| `--max-turns <MAX_TURNS>` | | `40` | Turns allowed per mission. |
| `--mission-timeout <MISSION_TIMEOUT>` | | `15m` | Time allowed per mission. `90s`, `15m`, `2h` or bare seconds. Zero is rejected. |
| `--max-tokens <MAX_TOKENS>` | | `6000000` | Input plus output tokens allowed in the whole run. `0` removes the limit. |
| `--mission-retries <MISSION_RETRIES>` | | `1` | Extra attempts for a mission that fails. |

## mads optimize

```text
mads optimize [OPTIONS] --reports <REPORTS> <RUN_DIR>
```

Starts a new run from a finished one and runs every mission again. The base run is not changed. To use it, see [Optimize a live account](../how-to/optimize-a-live-account.md). To see how it decides, see [How optimize decides](../explanation/how-optimize-decides.md).

| Argument or flag | Default | Description |
|---|---|---|
| `<RUN_DIR>` | | Finished run directory whose account is live in Google Ads. Required. |
| `--reports <REPORTS>` | | Folder with the CSV reports exported from Google Ads. Required. The report kinds and columns are in [Google Ads reports](google-ads-reports.md). |
| `--daily-budget <DAILY_BUDGET>` | the base run's | New daily budget of the whole account, in its currency. Greater than 0, at most 2 decimals. |
| `--app <STORE=ID>` | the base run's | App to promote, such as `google_play=com.example.app` or `app_store=6751919708`. Repeat it for one app per store. It replaces the apps of the base run. An unknown store, an id that does not fit its store, or two apps of one store exit `2`. An app that stays, with the same store and id, keeps its `optimize_for` and `conversion_action`. |
| `--status <paused\|enabled>` | the base run's | Status of the campaigns that are not in the account yet. It replaces `export.status` of the base run. A campaign already in the account that the plan keeps is exported enabled. |
| `--target-cpa <TARGET_CPA>` | the base run's, else none | The most you pay for one conversion, in the account currency. Greater than 0, at most 2 decimals, else exit `2`. |
| `--target-cpi <TARGET_CPI>` | the base run's, else none | The most you pay for one app install. App campaigns are judged by it. Same validation as `--target-cpa`. |
| `--target-cps <TARGET_CPS>` | the base run's, else none | The most you pay for one in-app action, such as a sign-up. With `--app-events`, App campaigns are judged by it in place of `--target-cpi`. Same validation as `--target-cpa`. |
| `--app-events <CSV>` | none | CSV from your product analytics with the columns `date`, `store` (`google_play` or `app_store`), `installs` and `in_app_actions`. |
| `--no-new-campaigns` | off | Changes only the campaigns the account already has. A plan with a campaign the account lacks is refused (`E45`) and names it. The budgets may sum to less than `budget.daily`: the leftover stays unused. The run keeps the mode, so `--resume` and `export` do too. A run made from it with `mads optimize` does not inherit it. `report.md` says the run ran in this mode. |
| `--only-campaign <NAME>` | none | Limits the run to this whole campaign. Nothing outside the campaigns of `--only-campaign` and `--only-group` gets a row in any file: they are treated like campaigns outside the run, so `--pause-outside-run` and `--outside-budget` are the only way one of them gets a row. A plan that takes over a campaign outside the scope is refused (`E47`). Repeat the flag for more campaigns. A name that is no campaign of the base run exits `2` before a directory is created. The scope implies `--no-new-campaigns`, is kept in the run, and a run made from it with `mads optimize` inherits it when no `--only-campaign` or `--only-group` is given. A new `--only-*` flag on such a run can only narrow the scope: a name the scope left out exits `2`, so make a base run without the scope to widen it. |
| `--only-group <NAME>` | none | Limits the run to this ad group or asset group, as `Group` or `Campaign / Group`. Its campaign stays as it is: no campaign row, `Campaign Status`, budget, bid strategy or campaign negative is written, and a plan that changes them or lists another group of the campaign is refused (`E47`). A name in more than one campaign exits `2` and lists the `Campaign / Group` forms to use. Repeat the flag for more groups. It needs the Editor file, so `--layout drive-folders` with it exits `2`. The refusal also covers a group scope inherited from the base run (with an explicit `--layout drive-folders` or the layout saved in the base run), and it happens before `prepare` and any mission, so no run directory is created. See `--only-campaign`. |
| `--pause-outside-run` | off | Writes a `Paused` row for each enabled campaign outside the run that has no conversion while the account converts, and has 100 clicks or more or over 10 percent of the account cost. A removed campaign is never touched. Without it, campaigns outside the run are left as they are. |
| `--outside-budget <CAMPAIGN=AMOUNT>` | none | A new daily budget for a campaign outside the run that keeps running. Repeat the flag for more campaigns. The text splits at the last `=`, so a name may hold `=` or `:`. The amount is greater than 0 with at most 2 decimals, else exit `2`. `guardrails.max_account_daily` counts this amount in place of the live budget, and the import writes only a `Budget` row for the campaign. A campaign in `guardrails.lock_budget` is refused with exit `1`, because the lock holds its budget. See [Optimize a live account](../how-to/optimize-a-live-account.md#6-set-account-guardrails-optional). |
| `--business <TOML>` | the base run's input | A newer `business.toml`, loaded like `mads generate` loads it: the catalog, strategy, research, design and logo files and the apps are read relative to the file. Its input replaces the input saved in the base run. The account of the base run stays the baseline and its scope rules stay. `--daily-budget`, `--app`, `--status`, `--target-cpa`, `--target-cpi`, `--target-cps` and `--guardrails` still win over the file. A file with no `[guardrails]` keeps the guardrails of the base run. The run keeps a copy of the file and its catalog in `input/`, and `report.md` has a [Business file](report-md.md#business-file) section. A file that cannot be read or is not valid exits `2` with the loader's message before a directory is created. |
| `--guardrails <TOML>` | the base run's | A TOML file with a `[guardrails]` table, `business.toml` included. It replaces the guardrails of the base run, and the `[guardrails]` of `--business`. See [business.toml](business-toml.md#guardrails). A file that cannot be read, has no `[guardrails]` table (a typo such as `[guardrail]` counts) or has a table that is not valid exits `2`. An empty `[guardrails]` table is valid and means no limits. |

To change one ad group and nothing else of a live account:

```bash
mads optimize ./out --reports ./reports --only-group "Discover wines"
```

It also takes the [run flags](#mads-generate) and the [agent flags](#agent-flags). It has no `[BUSINESS]` and no `--resume`.

`--layout` on `optimize` defaults to the layout saved in the base run's `run.json`, and to `bulk` when the base run has none. An explicit `--layout` wins.

`optimize` exits `1` before it creates a run directory when:

- the run directory does not exist or has no readable `workspace.json`
- the run has unfinished missions
- the reports folder holds no report mads knows
- the `--app-events` file cannot be read
- the plan budget plus the enabled campaigns outside the run is over `guardrails.max_account_daily` (`--pause-outside-run`, `--outside-budget` and `--daily-budget` count)
- `guardrails.max_account_daily` is set and an enabled campaign outside the run has no daily budget in the reports (`--pause-outside-run` pauses it, `--outside-budget` gives it one, and so does a campaigns report with the budget column)
- `guardrails.max_account_daily` is set and no campaigns report was read (export the Campaigns report, or Campaigns by day, with the budget column)
- an `--outside-budget` name is not a campaign outside the run in the reports, is paused or removed there, is a campaign of the run, is in `guardrails.lock_budget`, is paused by `--pause-outside-run`, or is given twice

It exits `2` before it creates a run directory when the base run was made with `mads generate --alongside` (or from one) and `--pause-outside-run` or `--outside-budget` is given.

The base run is read before the flags are checked, so a bad `--daily-budget`, `--target-*` or `--business` file with an unreadable base run exits `1`, not `2`. After the run directory exists, `optimize` prints a summary of the reports to stderr, just before the missions start.

## mads gaps

```text
mads gaps [OPTIONS] --reports <REPORTS> <BUSINESS>
```

Reads the Google Ads reports of a live account and lists the catalog products people search for that no keyword reaches. A model judges what each search and keyword is for, unless `--skip-intent` is given. Nothing is created in the account and no run directory is written. It writes `gaps.md` and `gaps.toml` in a new `gaps-<date>` folder of `--out` (UTC date), numbered (`gaps-<date>-2`) when that day already has one. The last line of stdout is the folder path.

| Argument or flag | Default | Description |
|---|---|---|
| `<BUSINESS>` | | Path to `business.toml`. It needs a `[catalog]`. Required. |
| `--reports <REPORTS>` | | Folder with the CSV reports exported from Google Ads. The keywords and the search terms reports are both required. Required. |
| `--out <OUT>` | `out` | Directory where the `gaps-<date>` folder is created. The judged intents are kept in `gaps-intent.json` here. |
| `--skip-intent` | off | No model is called. Texts already in `gaps-intent.json` keep their intent, the others count as commercial. |
| `--max-judged <MAX_JUDGED>` | `2000` | Most texts judged in one run, the most clicked first. The rest count as commercial until a later run judges them. |

It also takes the [agent flags](#agent-flags). A provider is needed only when some text is not judged yet.

### Which product a search is about

A search or a keyword is about a product when it holds every word of the product's `name` or of one of its `aliases`, in any order. Connectors such as `de`, `para`, `to` and `from` are not needed. When names of several products match, the name with the most words wins. Two products with the very same words, such as `A to B` and `B to A`, are told apart by the order of the words in the search. A search that still names several products is split: each gets an equal share of its clicks, impressions, cost and conversions, and it is never a seed.

### What a model judges

The texts tied to a product that `gaps-intent.json` does not know are judged in missions of 150 texts: searches with clicks and the keywords that can serve. Each gets `commercial`, `navigational` (phone, address, support) or `informational` (news, jobs, how-to). Only commercial ones count. A text no model judged counts as commercial. Before the missions start, `gaps` prints a rough token estimate. Every label is saved to `gaps-intent.json` as soon as its batch ends, also when the batch fails, so a later run judges only new texts. When some batches fail, `gaps` warns `<n> batches were not fully judged` and their texts count as commercial. When no batch judged anything, it exits `1` and writes no gaps files. Transcripts go to `transcripts/` in the gaps folder.

### What is covered

A keyword can serve when it is not paused or removed and its campaign and ad group are not either. The campaign and ad group status columns, and the keywords report's plain `Status` (such as `Campaign paused`), are read. A status no column gives counts as enabled. A commercial keyword that can serve and names a product reaches a search of that product by its match type: exact is the same text, phrase is the keyword's words in order, broad (or an unknown match type) is all of its words in any order. Close variants are not modeled.

A product's open demand is its commercial searches that no keyword reaches. Each product gets a path:

- `new_campaign`: its open clicks reach the demand bar.
- `covered`: a keyword names it and its open clicks are under the bar.
- `watch`: no keyword names it and its open clicks are under the bar.

The demand bar is the first quartile of clicks per ad group of the keywords report, counting the groups with clicks. Under 8 such groups it is the smallest one. The open CTR is weak when it is 30% or more under the CTR of the search terms that exact and phrase keywords reached, and the open searches have at least the first quartile of impressions per ad group. A weak CTR makes the product `priority = "high"`. It does not change the path.

### gaps.toml

One `[[campaign]]` per catalog `category` with `new_campaign` products, named `Gaps: <category>` (`Gaps: catalog` when the category is empty). A name the account already has, or that makes the same slug as another block's (such as `Gaps: Rosé` and `Gaps: Rose`), gets a number, such as `Gaps: Stations 2`. Each `[[campaign.product]]` has `approved = false`: set it to `true` on the products to build. [`mads generate --alongside`](#build-next-to-a-live-account) builds the approved ones. Its `keywords` are up to 20 phrase keywords from its open searches with clicks, leaving out searches split with another product, searches that hold a brand term, and searches excluded in every campaign and ad group that served them. Each `[[campaign.live_negative]]` lists those keywords as exact negatives for a live campaign that served them and does not already exclude them. A campaign paused or removed in the campaigns report, or whose every keyword the keywords report shows stopped, gets none. Nothing exports them. There is no limit on products per campaign.

### gaps.md

It shows how the account was read (period, files that are not a report, the bars, the clicks left out as non-commercial, the texts not judged), each suggested campaign with its 20 products with the most open cost, the covered products whose covered searches have a weak CTR, the products to watch, up to 20 commercial searches no product matches (brand terms left out), and the split searches. Performance Max does not show its searches in the search terms report, so the demand it serves is not counted.

```text
Products: 2. With open demand: 1. To watch: 0. Covered: 1. To approve in gaps.toml: 1 (suggested campaigns: 1).
3 searches and keywords were not judged and counted as commercial
out/gaps-2026-12-17
```

`gaps` exits `2` when `business.toml` cannot be loaded, it has no catalog, the reports folder cannot be read or holds no report mads knows, the keywords or search terms report is missing, or a provider is needed and missing or not ready. Nothing is written then. It exits `1` when `gaps-intent.json` cannot be read or is not valid (it is never overwritten then), when the model judged nothing, or a file cannot be written.

## mads export

```text
mads export [OPTIONS] <RUN_DIR>
```

Reruns cross negatives, validation, the URL check and the file export on the run's `workspace.json`. It calls no model. To use it, see [Resume or re-export a run](../how-to/resume-a-run.md).

| Argument or flag | Default | Description |
|---|---|---|
| `<RUN_DIR>` | | Run directory with a finished run. Required. |
| `--skip-url-check` | off | Do not request the final and sitelink URLs. |
| `--max-ad-groups <MAX_AD_GROUPS>` | `50` | Ad groups allowed in the whole account. |
| `--layout <LAYOUT>` | the layout saved in `run.json`, else `bulk` | Same values as for `generate`. |

`export` has no image model. It reuses the pictures in `google-ads/editor/images/`, and a missing one fails with `E20`.

`export` exits `1` when the directory does not exist or a mission is unfinished.

Every export first removes the CSV files of the earlier export from `google-ads/`, `google-ads/bulk/` and `google-ads/editor/`, and the `google-ads/automation/` folder, then writes the new set. A failed export (exit `3`) leaves none of them. Pictures in `editor/images/` stay.

## mads providers

```text
mads providers [OPTIONS]
```

Prints the provider table, a blank line, and the image provider table. It exits `0` in every case.

```text
PROVIDER         KIND  STATUS
anthropic        api   missing ANTHROPIC_API_KEY
openai           api   missing OPENAI_API_KEY
gemini           api   missing GEMINI_API_KEY
openrouter       api   missing OPENROUTER_API_KEY
groq             api   missing GROQ_API_KEY
deepseek         api   missing DEEPSEEK_API_KEY
xai              api   missing XAI_API_KEY
ollama           api   ready
openai-compat    api   ready
claude-cli       cli   ready
codex-cli        cli   `codex` not found in PATH
gemini-cli       cli   `gemini` not found in PATH

IMAGE PROVIDER         STATUS
gemini                 missing GEMINI_API_KEY
openai                 missing OPENAI_API_KEY
none                   ready
```

This is the output on a machine with no keys set and `claude` on the `PATH`. Yours differs.

| Status | Meaning |
|---|---|
| `ready` | An API provider with its key set, a provider that needs no key, or an agent CLI that was found. |
| `missing <ENV_VAR>` | The provider needs that variable and it is unset or empty. |
| `` `<name>` not found in PATH `` | The agent CLI executable is not found. |

For an agent CLI, the check looks at the `MADS_CLAUDE_BIN`, `MADS_CODEX_BIN` or `MADS_GEMINI_BIN` override first, then at `PATH`.

## Environment variables

| Variable | Read by | Description |
|---|---|---|
| `MADS_FORMAT` | all commands | Same as `--format`. |
| `RUST_LOG` | all commands | Log filter. Overrides `-v`. |
| `GITHUB_ACTIONS` | all commands | `auto` format picks `github` when it is `true`. |
| `GITHUB_STEP_SUMMARY` | `github` format | File that gets `report.md` appended. |
| `MADS_PROVIDER`, `MADS_MODEL`, `MADS_PLAN_MODEL`, `MADS_BASE_URL` | `init`, `generate`, `optimize` | Same as the agent flags. |
| `MADS_API_KEY` | `openai-compat` | Key sent to the endpoint. Optional. |
| `MADS_CLAUDE_BIN`, `MADS_CODEX_BIN`, `MADS_GEMINI_BIN` | agent CLI providers, `providers` | Path to the executable. |
| `MADS_IMAGE_PROVIDER`, `MADS_IMAGE_MODEL` | `generate`, `optimize` | Same as the image flags. |
| `MADS_ALLOW_PRIVATE_HOSTS` | `init` | Allows loopback and private hosts. |

The full list, including provider keys, is in [Environment variables](environment-variables.md).

## Next

- [Exit codes and errors](exit-codes-and-errors.md)
- [Providers](providers.md)
- [Environment variables](environment-variables.md)
