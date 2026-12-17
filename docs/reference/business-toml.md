# business.toml reference

Look up every table and key of `business.toml` with its type, default and the rule mads checks when it loads the file.

Unknown keys are rejected in every table. A bad file exits with code `2` and the message names the key. See [Exit codes and errors](exit-codes-and-errors.md). For how to choose the values, see [Write the business file](../how-to/write-the-business-file.md).

## Conventions

- Lengths count Unicode characters after trimming spaces at both ends.
- Paths in `file` and `logo` keys are relative to the directory that holds `business.toml`.
- Money keys are numbers greater than 0 with at most 2 decimals. mads stores them as integer cents.
- A list entry that fails names its index, for example `business.competitors[1]` or `business.pages[0].url`.

## Tables

| Table | Required | Repeats |
|---|---|---|
| `[business]` | yes | no |
| `[[business.pages]]` | no | yes, at most 20 |
| `[budget]` | yes | no |
| `[export]` | no | no |
| `[google_ads]` | no | no |
| `[guardrails]` | no | no |
| `[catalog]` | no | no |
| `[research]` | no | no |
| `[brand]` | no | no |
| `[design]` | no | no |
| `[campaigns]` | no | no |
| `[app]` or `[[app]]` | no | one per store |
| `[focus]` | no | no |
| `[strategy]` | no | no |

## [business]

| Key | Type | Required | Default | Rule |
|---|---|---|---|---|
| `name` | string | yes | | 1 to 80 characters. |
| `url` | string | yes | | Absolute `http` or `https` URL. |
| `language` | string | yes | | BCP 47 tag such as `pt-BR`. The primary subtag has 2 or 3 letters. Every other subtag has 2 to 8 letters or digits. The CSV `Language` column gets the primary subtag. |
| `locations` | string array | yes | | 1 to 10 entries. Each is 1 to 80 characters, has no `;` and does not repeat another entry (compared lowercase). Written to the location cell joined with `;`. |
| `goal` | string | yes | | 1 to 200 characters. |
| `description` | string | yes | | 20 to 4000 characters. |
| `conversion_tracking` | bool | no | `false` | None. |
| `brand_terms` | string array | no | `[lowercase(name)]` | Each entry 1 to 80 characters. An empty list is accepted and replaces the default. |
| `competitors` | string array | no | `[]` | Each entry 1 to 80 characters. |
| `avoid` | string array | no | `[]` | Each entry 1 to 80 characters. Ad texts and keywords may not contain an entry (`E05` for texts, `E50` for keywords). |
| `third_party_terms` | string array | no | `[]` | Third party product names ads may cite, for example `Acme Phone`. Each entry 1 to 80 characters, at most 50 entries, none repeated after `normalize`. Ad text that uses one gets `W01`, like a competitor name. |
| `restricted` | string array | no | `[]` | Any of `alcohol`, `gambling`, `healthcare`, `financial_services`, `political`, `sexual_content`. Any other value is a parse error. `mads init` always writes the key, `[]` included. |

For what `restricted` changes in a run, see [Restricted categories](../explanation/restricted-categories.md).

### [[business.pages]]

Repeat the table for each page. Each page is part of the [allowed URLs](#allowed-urls).

| Key | Type | Required | Rule |
|---|---|---|---|
| `name` | string | yes | 1 to 80 characters. |
| `url` | string | yes | Absolute `http` or `https` URL. |

More than 20 pages fails with `business.pages: at most 20 pages`.

## [budget]

| Key | Type | Required | Default | Rule |
|---|---|---|---|---|
| `daily` | number | yes | | Money. The campaign budgets of a plan must add up to it (`E06`). |
| `currency` | string | yes | | 3 uppercase ASCII letters. Shown in `report.md` and given to the agents. It is not written to the CSV files. |
| `max_cpc` | number | no | none | Money. A CPC above it fails with `E11`. |
| `target_cpa` | number | no | none | Money. The most you pay for one conversion. `mads optimize` compares each campaign with it. |
| `target_cpi` | number | no | none | Money. The most you pay for one app install. `mads optimize` judges App campaigns with it. An App campaign is not judged by `target_cpa`. |
| `target_cpa_in_app` | number | no | none | Money. The most you pay for one in-app action. With `mads optimize --app-events` it judges App campaigns in place of `target_cpi`. It is also written as `Target CPA` for an app that optimizes for `in_app_actions`. |

See [Optimize a live account](../how-to/optimize-a-live-account.md) for how the targets are used.

## [export]

The whole table is optional.

| Key | Type | Default | Rule and effect |
|---|---|---|---|
| `status` | `"Paused"` or `"Enabled"` | `"Paused"` | Exact case. Written to `Campaign status` for campaigns that are not in the account yet. In `mads optimize`, a campaign the live account has and the plan keeps is exported `Enabled` whatever this says. |
| `url_suffix` | string | `utm_source=google&utm_medium=cpc&utm_campaign={mads_campaign}&utm_content={adgroupid}&utm_term={keyword}` | `{mads_campaign}` becomes the campaign slug. Any other `{...}` is a Google ValueTrack parameter and stays as written. |
| `eu_political_ads` | bool | `false` | Written as `Yes` or `No`. |
| `decimal_comma` | bool | `true` when the primary language subtag is `pt`, `es`, `fr`, `de` or `it`, otherwise `false` | Prints CPCs and budgets with a comma in the `bulk/` CSV files and in `report.md`. `editor/account.csv` and the automation package always write money with a dot. |

## [google_ads]

The whole table is optional. The automation package reads it. See [Automation package](automation-package.md).

| Key | Type | Default | Rule and effect |
|---|---|---|---|
| `customer_id` | string | empty | 10 digits, or `123-456-7890`. Empty leaves the Customer ID setting blank and raises `W11`. `000-000-0000` and `0000000000` are rejected. |
| `tracking_template` | string | empty | 1 to 2048 characters when set. `{mads_campaign}` becomes the campaign slug. Empty means `{lpurl}?` followed by `export.url_suffix`. |
| `devices` | string | empty | 1 to 80 characters when set. Written as given, for example `Mobile;Desktop;Tablet`. |
| `labels` | string array | `[]` | Each entry 1 to 80 characters, trimmed, with no `;`. Joined with `;` into the Label column. |
| `app_id` | string | empty | A Google Play package such as `com.example.app`, or a numeric App Store id. Without it the package has no `Structure/S8. App Extension.xlsx`. |

## [guardrails]

The whole table is optional. These are limits that `mads optimize` enforces in validation: a plan that crosses one is refused and has to change. `mads generate` and `mads init` do not use them. See [Validation rules](validation-rules.md) for `E41` to `E44`.

| Key | Type | Default | Rule and effect |
|---|---|---|---|
| `max_account_daily` | number | none | Money key, and at least `budget.daily`. The most the whole account may spend a day: the plan plus the enabled campaigns outside the run, at the budget the campaigns report shows, or the one `mads optimize --outside-budget` gives it. A campaign with no status in the report counts. An enabled campaign outside the run with no budget in the reports cannot be counted: `E41` names it, and `mads optimize` stops before it creates a run. With no campaigns report read at all, nothing outside the run is known, so `E41` fails the same way. Over the cap, `E41`. `mads optimize` also stops before it creates a run when `budget.daily` alone leaves no room. |
| `no_budget_increase` | string array | `[]` | Campaign names. Each entry 1 to 80 characters, and two entries that match after `normalize` are an error. A listed campaign gets no more daily budget than it runs with: the live budget when the campaigns report has one, otherwise the budget the reports give a campaign outside the run that the plan names, otherwise the one the base run exported. A campaign with no known budget is not checked. A name that no campaign has protects nothing. Over it, `E42`. |
| `lock_budget` | string array or table of name to number | `[]` | An array of campaign names, with the same checks as `no_budget_increase`. A listed campaign keeps exactly the daily budget it runs with, up or down, resolved in the same order. A campaign with no known budget is not checked, and neither is one the plan leaves out. A table of campaign name to daily budget moves a campaign to that value and holds it there. Each name has the same checks, each value is a money key (greater than 0, at most 2 decimals), and a bad value is reported as `guardrails.lock_budget.<name>`. A table value holds even when no report knows the live budget. A name in both lists is checked only by the lock, so it gets one `E44`. The lock also skips `E27` for that campaign when its budget is known, or when the table sets it. With the array form and no known budget `E27` stays. Locked budgets count in `budget.daily` and in `max_account_daily`. `mads optimize` refuses `--outside-budget` for a locked campaign (exit `1`), because the lock holds its budget. Any other value, `E44`. |
| `lock_final_urls` | bool | `false` | The optimizer never rewrites a final URL. A group keeps the URL its enabled ads run with in the Ads report (the base run's URL when the report has no enabled ad for it), in new ads and in replacement ads, and a plan that writes another page, even another page of the site, gets `E43`. Groups with no enabled ad in the report and none in the base run are free. |
| `final_url_allow` | string array | `[]` | Pages a locked group may move to. At most 20 entries, each 1 to 2048 characters and an http or https URL, and no two on the same page after a trailing `/` is dropped. Used only with `lock_final_urls`, and ignored without it. A group that runs may move from the URL it runs with to a listed page, and the plan writes the entry as listed. The page still has to pass `E07` and the focus, so a listed page the site does not have is refused. Any other move, `E43`. |
| `final_url_set` | table of name to URL | `{}` | Pages a group must end on. A name is `Campaign / Group` or a campaign name that covers all its groups, and a `Campaign / Group` entry wins over a campaign entry. Names compare with `normalize`, each is 1 to 160 characters, with no empty part and no repeat. Each value is an http or https URL of 1 to 2048 characters. A plan that puts a named group on another page is refused with `E46`, and an empty `final_url` takes the listed page as written. It wins over `lock_final_urls` and `final_url_allow`: a locked group moves to the page even when it is not listed there. The page still has to pass `E07` and the focus. The same check runs in `upsert_ad_group` and `upsert_asset_group`. An App campaign ignores it, since its ads link to the store page. A campaign name that contains ` / ` is ambiguous for the `runs_on` shown to the agents, but the match itself uses the whole key. |
| `lock_networks` | bool | `false` | Search campaigns stay on Google search, without Search Partners or Display. The export writes `Google search` for every Search campaign whatever the account reports, so this key states the rule and the plan has no network field to check. |
| `rewrite_only_on_findings` | bool | `false` | A Search ad is rewritten only for a finding: a text rated Low that ran, or an ad that trails the best one of its group. A rewrite with no finding is left out of the files in every group, not only in one that serves three ads. No test ad is added and nothing is paused, and the next `mads optimize` starts from the ad that serves. It also holds a rewrite when the report shows the old ad paused, and one in a group with no Ads report, since only a text rated Low can be a finding there. App and Demand Gen ads are not affected. |

The table is read from the base run. A `[guardrails]` added to `business.toml` after `mads generate` is not seen by `mads optimize <run>`: pass the file with `--guardrails`, which replaces the table of the base run. The file must have the `[guardrails]` table: a file without it, or with a typo such as `[guardrail]`, exits `2` with `no [guardrails] table` instead of wiping the limits. An empty `[guardrails]` table is valid and means no limits.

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

To move a campaign to a value and hold it there, give `lock_budget` a table instead of an array. The array and the table cannot be mixed in one key.

```toml
[guardrails]
lock_budget = { "App installs" = 616.49 }
```

Pick the key that matches the limit:

- `max_account_daily` for a hard ceiling on what the whole account spends.
- `no_budget_increase` for a campaign that may shrink but not grow.
- `lock_budget` for a campaign whose budget is set somewhere else, such as a contract or another team. Use the table form to set the value yourself.
- `lock_final_urls` when someone else owns the landing pages.
- `final_url_allow` with `lock_final_urls` when a group has to move to a known page and the rest stay put.
- `final_url_set` when a group has to end on a page: the allow list only permits a move, this forces it.
- `lock_networks` to state that Search stays on Google search.
- `rewrite_only_on_findings` when a new Search ad needs a reason, such as a catalog whose ads should not change without one.

The run always sums to `budget.daily`, so the plan has to fit the locked budgets inside it. When `budget.daily` cannot hold the locked budgets plus at least 1.00 for every other campaign, no plan passes. Run `mads optimize` with a `--daily-budget` that leaves room, or take the campaign off the list with `--guardrails`.

## [catalog]

| Key | Type | Required | Description |
|---|---|---|---|
| `file` | path | yes, when the table exists | Path to `catalog.csv`. A missing file is an error. |

Without `[catalog]` the catalog is empty. The columns of the file are in [catalog.csv](catalog-csv.md).

## [research]

| Key | Type | Required | Description |
|---|---|---|---|
| `file` | path | yes, when the table exists | Markdown research notes. At most 20000 characters. |

A longer file fails with the key `research.file`. A missing file is an error. `mads init` writes `research.md` and this table. The plan agent gets the text from `get_business` as `research`. Without `[research]` the plan runs without notes.

## [brand]

| Key | Type | Required | Description |
|---|---|---|---|
| `logo` | path | yes, when the table exists | The logo for image campaigns. |

The file must meet all of these.

| Check | Value |
|---|---|
| Format | PNG or JPEG |
| Size | At most 150 KB (153600 bytes) |
| Smallest side | 144 pixels |
| Shape | Square, with a 1 percent tolerance on the ratio |

A failure uses the key `brand.logo` and names the file path, for example `brand.logo: <path>: 400x200 is not square`. A missing file is an error. `mads init` writes `brand/logo.png` and this table when it finds a logo on the site. See [Add image campaigns](../how-to/add-image-campaigns.md).

## [design]

| Key | Type | Required | Description |
|---|---|---|---|
| `file` | path | yes, when the table exists | `DESIGN.md`, the brand identity of image campaigns. At most 8000 characters. |

A longer file fails with the key `design.file`. The image campaign agent gets the whole file in `get_brief`. The hex colors listed under its `## Colors` heading go into every prompt sent to the image model. See [Image campaigns](../explanation/image-campaigns.md).

## [campaigns]

| Key | Type | Required | Description |
|---|---|---|---|
| `formats` | string array | no | Formats the account must have, at least one campaign each. Values: `search`, `performance_max`, `demand_gen`, `app_installs`. |
| `negatives` | array of tables | no | Campaign negatives every Search campaign of the run carries. Each entry has `text` and an optional `match`, `phrase` (default) or `exact`. |

Without `formats` the plan agent picks the formats. A plan that leaves one out fails with `E21`.

Checked when the file loads, with the key `campaigns.formats`:

| Check | Message |
|---|---|
| Empty list | `list at least one format, or remove [campaigns]` |
| A format twice | `<format> is listed twice`, with the format label, for example `Demand Gen is listed twice` |
| `performance_max`, `demand_gen` or `app_installs` without `[brand]` | `<format> needs [brand] logo`, with the label `Performance Max`, `Demand Gen` or `App - Installs` |
| `performance_max` with `conversion_tracking = false` | `Performance Max needs business.conversion_tracking = true` |

An unknown format name is a parse error. `mads generate` also exits `2` when an image format or `app_installs` is listed and the run has no image model. `mads optimize` only does so for a format the base run has no campaign of.

```toml
[campaigns]
formats = ["search", "demand_gen"]
```

### Required negatives

`negatives` lists the negatives the advertiser requires, for example `free` or `jobs`. Every Search campaign gets them: `set_account_plan` seeds them, `set_campaign_negatives` adds back any the agent leaves out, and a campaign that still lacks one fails with `E49`. `get_business` and `get_brief` show them as `required_negatives`. A keyword one of them blocks fails with `E09`, and the message names the required negative. In `mads optimize` this also refuses a kept group whose live keyword is blocked, so check the list against the keywords that run. Image and App campaigns take no negatives and are skipped.

Checked when the file loads, with the key `campaigns.negatives[<i>]`, or `campaigns.negatives` for the count:

| Check | Message |
|---|---|
| More than 50 entries | `must have at most 50 entries` |
| `text` not 1 to 80 characters after trimming | `must be 1 to 80 chars, got <n>` |
| More than 10 words | `at most 10 words` |
| A character keywords cannot have (the list under `E08`) | `character '<c>' is not allowed` |
| The same text twice after `normalize`, whatever the match type | `repeats another negative` |

An unknown `match` value, or an unknown key in an entry, is a parse error. The 50 entry cap leaves room under the 100 campaign negatives limit (`E13`).

```toml
[campaigns]
negatives = [
  { text = "free" },
  { text = "jobs", match = "exact" },
]
```

## [app] and [[app]]

`[app]` is one app. `[[app]]` is a list, at most one per store. Each App campaign promotes one of them.

| Key | Type | Required | Default | Rule |
|---|---|---|---|---|
| `store` | string | yes | | `google_play` or `app_store`. |
| `id` | string | yes | | Google Play: a package name with at least one `.` and only letters, digits, `.` and `_`. App Store: digits only. |
| `optimize_for` | string | no | `installs` | `installs` or `in_app_actions`. Any other value is a parse error. |
| `conversion_action` | string | with `in_app_actions` | empty | Name of the in-app conversion action in Google Ads, trimmed. Empty with `in_app_actions` fails with the key `app.conversion_action`. A value with `installs` fails with the same key. |

Rules checked when the file loads:

- A second app on the same store fails with the key `app.store`.
- A bad `id` fails with the key `app.id`.
- An `app_installs` campaign without an app for its store fails with `E24`.
- An app that `mads init` finds on the site replaces a hand-written one of the same store. A store the site does not link keeps yours.

```toml
[[app]]
store = "google_play"
id = "com.vinellu.app"

[[app]]
store = "app_store"
id = "6751919708"
optimize_for = "in_app_actions"
conversion_action = "Sign up"
```

With `optimize_for = "in_app_actions"` the Editor file gets `In-app actions` in `Campaign optimization`, a `Conversion action` column and, when `budget.target_cpa_in_app` is set, `Target CPA`. Only `Installs` was checked against a real Editor export. The in-app names are unverified. See [Editor file](editor-file.md). The automation package does not write the goal.

## [focus]

With `[focus]` the account advertises one offer, not the whole business.

| Key | Type | Required | Rule |
|---|---|---|---|
| `name` | string | yes | 1 to 80 characters. |
| `urls` | string array | yes | 1 to 10 absolute `http` or `https` URLs. |
| `terms` | array of string arrays | no | At most 5 groups. Each group has 1 to 10 terms of 1 to 80 characters. |

What it enforces in a plan:

- Every final URL must be one of `urls` (`E22`). Sitelinks may go elsewhere.
- Every keyword must contain one term of each group (`E23`).
- Every URL in `urls` is also in the [allowed URLs](#allowed-urls).

`mads init --focus` writes the table.

```toml
[focus]
name = "Bus Belo Horizonte to Sao Paulo"
urls = [
  "https://www.buser.com.br/onibus/belo-horizonte-mg/sao-paulo-sp",
  "https://www.buser.com.br/onibus/sao-paulo-sp/belo-horizonte-mg",
]
terms = [["bh", "belo horizonte"], ["sp", "sao paulo"]]
```

With these terms `clickbus bh sp` passes `E23` and a bare `clickbus` fails.

## [strategy]

`mads init --strategy` writes this table and the `STRATEGY.md` it points to. See [Strategies](../explanation/strategies.md) and [Pick a strategy](../how-to/pick-a-strategy.md).

| Key | Type | Required | Rule |
|---|---|---|---|
| `name` | string | yes | 1 to 80 characters. |
| `intent` | string | yes | `purchase`, `consideration` or `discovery`. |
| `products` | string array | yes | 1 to 50 absolute `http` or `https` URLs, in priority order. |
| `min_share` | integer | yes | Percent of the non-brand budget the product campaigns get, 0 to 100. A plan below it fails with `E33`. `mads optimize` turns `E33` into warning `W14`. |
| `file` | path | no | Text for the agents. At most 8000 characters. |

Checked when the file loads:

| Check | Key |
|---|---|
| `products` has 1 to 50 absolute URLs | `strategy.products` |
| With `[focus]`, every product is one of its `urls` | `strategy.products` |
| `min_share` is 0 to 100 | `strategy.min_share` |
| `intent = "purchase"` with a non-empty `business.restricted` | `strategy.intent` |
| `file` has at most 8000 characters | `strategy.file` |
| Every product has a catalog item with the same page | `strategy.products` |

Products compare by page. A trailing `/` and a leading `www.` make no difference. The query string does (`?id=1` and `?id=2` are different products). The catalog check runs when mads reads the catalog, so a `[strategy]` without `[catalog]` fails.

```toml
[strategy]
name = "need"
intent = "purchase"
products = ["https://vinellu.com/w/alamos-malbec"]
min_share = 80
file = "STRATEGY.md"
```

## Allowed URLs

A final URL or sitelink URL is accepted only when it is in the allowed set. Anything else fails with `E07`.

The set is:

- `business.url`
- every `business.pages[].url`
- every catalog `url`
- every `focus.urls` entry

URLs compare after normalization. The scheme and host are lowercased, the default port and the fragment are removed. The path and the query stay as written, so `/a` and `/a/` differ.

## What mads init keeps with --force

`mads init --force` rewrites `business.toml` and keeps what you wrote by hand in these places.

| Kept | Where |
|---|---|
| `max_cpc`, `target_cpa`, `target_cpi`, `target_cpa_in_app` | `[budget]` |
| The whole table | `[export]`, `[campaigns]`, `[google_ads]`, `[guardrails]` |
| Apps | `[app]` or `[[app]]` |

There is one exception. A kept `guardrails.max_account_daily` below the new `budget.daily` would make the file invalid, so init drops that key, keeps the rest of `[guardrails]` and says so in a `keep` step (`dropped guardrails.max_account_daily (<cap>) from the old business.toml: it is below the new budget.daily (<daily>)`).

## Complete example

```toml
[business]
name = "Vinellu"
url = "https://vinellu.com"
language = "pt-BR"
locations = ["Brazil"]
goal = "cadastros no app"
description = """
App social de vinhos. A foto do rótulo mostra nota, safra,
harmonização e reviews. Mais de 170 mil rótulos. Grátis.
"""
conversion_tracking = false
brand_terms = ["vinellu"]
competitors = ["Vivino"]
avoid = ["melhor do mundo"]
restricted = ["alcohol"]

[[business.pages]]
name = "Baixe o app"
url = "https://vinellu.com/app"

[budget]
daily = 50
currency = "BRL"
max_cpc = 3.0

[export]
status = "Paused"
eu_political_ads = false

[catalog]
file = "catalog.csv"

[research]
file = "research.md"

[brand]
logo = "brand/logo.png"

[design]
file = "DESIGN.md"
```

## Error messages

Real output for a typo in a key. The list ends with `restricted`.

```text
error: TOML parse error at line 8, column 1
  |
8 | languge = "en"
  | ^^^^^^^
unknown field `languge`, expected one of `name`, `url`, `language`, `locations`, `goal`, `description`, `conversion_tracking`, `brand_terms`, `competitors`, `avoid`, `third_party_terms`, `pages`, `restricted`
```

Value errors have the form `<key>: <message>`. Exit code `2`.

```text
business.name: must be 1 to 80 chars, got 0
business.url: must be an absolute http(s) URL
business.language: must be a BCP 47 tag such as pt-BR
business.locations: must have 1 to 10 locations
business.locations[1]: must not contain `;`
business.locations[1]: repeats another location
business.goal: must be 1 to 200 chars, got <n>
business.description: must be 20 to 4000 chars, got <n>
business.pages: at most 20 pages
budget.daily: must be greater than 0 with at most 2 decimals
budget.currency: must be 3 uppercase letters
budget.max_cpc: must be greater than 0 with at most 2 decimals
google_ads.customer_id: use 10 digits or 123-456-7890
google_ads.customer_id: 000-000-0000 is a placeholder: leave customer_id empty or set the real account id
google_ads.app_id: Google Play takes a package name such as com.example.app, the App Store a numeric id
guardrails.max_account_daily: must be greater than 0 with at most 2 decimals
guardrails.max_account_daily: must be at least budget.daily (50)
guardrails.no_budget_increase[1]: repeats another campaign
guardrails.lock_budget[1]: repeats another campaign
guardrails.lock_budget.App installs: must be greater than 0 with at most 2 decimals
app.store: one app per store: a second app of the same store cannot have its own campaign
app.id: Google Play takes a package name such as com.example.app, the App Store a numeric id
```

The `E` and `W` codes are in [Validation rules](validation-rules.md).

## Next

- [Write the business file](../how-to/write-the-business-file.md)
- [catalog.csv](catalog-csv.md)
- [Validation rules](validation-rules.md)
