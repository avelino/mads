# mads

Rust CLI that turns a business description into Google Ads bulk-upload CSVs, with LLM agents deciding and deterministic code enforcing Google's limits. Crates: `mads-core` (library, no network), `mads-providers` (LLM and HTTP adapters), `mads-cli` (the `mads` binary). Design spec: `docs/superpowers/specs/2026-10-01-mads-v1-design.md`. Section 16 lists where the code differs from it: the code wins.

## Commands

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace   # the gate
cargo build -p mads-cli && target/debug/mads --help
MADS_IT=1 cargo test -p mads-providers --test it_claude -- --ignored --nocapture   # real claude, spends tokens
```

Run the whole flow offline with the hidden `replay` provider: see `crates/mads-cli/tests/e2e.rs` for scripts. Report "done" only with the gate at exit 0.

## Architecture

- `mads-core` never touches the network. It defines the traits (`ChatModel`, `Driver`, `Web`, `SiteFetch`, `ToolHost`) and `mads-providers` implements them. `mads-cli` depends on both.
- A run is missions: `plan`, then one `campaign:<slug>` per campaign in parallel, then deterministic post-processing (cross negatives, validate, URL check, export). `mads init` is a separate single mission. `mads optimize` prepares a new run from a finished one plus Google Ads report CSVs (`src/perf`, `workspace.live`) and runs the same missions. Reports are told apart by their columns in `src/perf/table.rs`: search terms, keywords, campaigns, by day, ad groups, assets, conversion actions (`src/perf/conversions.rs`) and networks (`src/perf/networks.rs`). With `--app-events` it also reads the advertiser's analytics CSV (`src/perf/app_events.rs`) and gives each App campaign its in-app action numbers. Campaigns outside the run are read too (`src/perf/outside.rs`) and the live account is compared with what the base run exported (`src/perf/drift.rs`): both become findings, a report section and `live_rules`.
- Agents work only through typed tools (`crates/mads-core/src/tools`, `src/init/tools.rs`). API providers loop over `ChatModel`. Agent CLIs reach the same tools through a per-mission MCP server (`mads-providers/src/mcp.rs`).
- Output per ad platform: `out/<run>/google-ads/`: `bulk/` (five CSVs, web bulk upload only) and `editor/account.csv` (the only file to import into Editor), plus `report.md` (it opens with a notice that says so), `workspace.json`, `events.ndjson`, `transcripts/`.

## Invariants

- `data/` is the golden reference. `crates/mads-core/tests/golden.rs` must keep exporting files 1 to 5 (under `bulk/`) byte for byte.
- A tool validates before it writes and never panics. A failed call changes nothing and returns `ok:false` with issues.
- Tool schemas stay portable: no `$ref`, `anyOf`, `oneOf` or nullable types (a test enforces it).
- No `unwrap` outside tests. Tests come first and must fail for the right reason before the code exists.
- Money is `Cents` (integer). Keyword text and limits compare through `normalize` and `char_len`.

## Looks like a bug, is a decision

- Only `manual_cpc` bidding is accepted. Maximize clicks and conversions return `UNSUPPORTED`.
- Campaigns outside the run are left alone. Only `--pause-outside-run` writes a `Paused` row, for the enabled ones flagged as spending without converting, in the Editor file and in S1.
- In `mads optimize`, a bid strategy the live account has and the plan does not (`bids_unlike`) is left alone in both files: `Bid Strategy Type` in `editor/account.csv` and `Bid strategy type` in `bulk/1-campaign.csv` stay empty.
- Pause rows for keywords of a kept ad group come from `dropped_items` (`google/editor.rs`), shared with the drive-folders layout. With a keyword report, the baseline is the enabled keywords that report lists, of any match type (Broad included). Without one, it is the base run's keywords.
- Campaign negatives are expanded into every ad group row of `4-negative-keywords.csv`. The Editor file writes them once per Search campaign as `Campaign Negative Phrase` or `Campaign Negative Exact` with an empty Ad Group. Ad-group negatives stay `Negative Phrase` or `Negative Exact` on that group.
- Sitelinks, callouts and snippets are validated but not exported. M11 waits for real Google templates in `data/templates/`.
- An app with `optimize_for = "in_app_actions"` writes `In-app actions`, `Conversion action` and `Target CPA` in the Editor file. Only `Installs` was checked against a real export, so those names are unverified and the file has the two extra columns only when such a campaign exists. The drive-folders layout ignores the goal.
- With `target_cpa_in_app` and app events, an App campaign is judged by cost per in-app action of its whole store, not by `target_cpi`. Two App campaigns of one store share that number.
- Pins: `Rsa.headline_pins` and `description_pins` hold a text and a position (headlines 1 to 3, descriptions 1 or 2). The position columns (`Headline N position`, `Description N position`, N up to 15 and 4) come after the others in `editor/account.csv` and after `Final URL` in `bulk/5-responsive-search-ads.csv`, only when some ad pins a text. Their names are not verified against a real export. A headline pinned to position 1 replaces `headlines[0]` as the one `E36` checks (the proven winner holds the slot, `E37` still asks for keywords in the other headlines); `E38` is a bad or double position, `E39` a pin of a text the group does not write itself.
- A replaced ad is detected by content when the kept group's exported ad text, final URL or pins differ from the baseline's (pictures are not in the file, so they do not count). `dropped_items` then gives `Dropped::AssetAd` (App and Demand Gen, always paused), `Dropped::Ad` (Search RSA whose old texts include a Low text that ran, the `LowAssets` finding, or that a `TrailingAd` names), `Dropped::AdTest` (any other Search RSA, when the old ad is not shown paused in the Ads report) or `Dropped::AdHeld`. Pausing an enabled ad needs a finding: a serving count alone never pauses. `AdTest` writes no row: the new ad is enabled next to the old one, and `AD_TEST_DAYS` is documentation only because the report has no start date per ad. A serving ad that is not the exported one and that a `TrailingAd` names is a `Dropped::LiveAd` (a paused row with the report's content and URL). The new ad needs room: when the serving ads, minus the ones this import pauses, plus the new one exceed `MAX_ENABLED_RSA` (3), the rewrite is `AdHeld`. Then no exporter writes the new ad (`held_rsa` names the groups, `export_editor_live` and `export_csvs` skip the row), nothing is paused, and the report says so (`OldAd::Held`). `workspace.json` still holds the held rewrite, so `optimize::prepare` calls `restore_held_ads` to put the baseline ad back before the next run. Report rows of one ad id (or one creative) are summed before judging (`AdGroupPerf::serving_ads`). Ads are judged on measured rates (`AdFinding::TrailingAd`, constants `AD_JUDGE_CLICKS`, `AD_JUDGE_CONVERSIONS`, `AD_GAP_PCT` in `perf/model.rs`) and ad strength is never read for findings. The Paused row repeats the old ad's headlines, descriptions, paths and pins because an import file has no other key. In `bulk/5-responsive-search-ads.csv` that row is `Action` `Edit`, `Ad status` `Paused`: both values and matching an ad by content are unverified. The drive-folders layout ignores `Dropped::Ad`, `Dropped::LiveAd`, `Dropped::AdHeld` and `Dropped::AssetAd`: it pauses no ad.
- A text rated Low that also converted is Low: `E40` refuses it and `W16` never restores it (the rating wins over the conversion). The cap never evicts a pinned or `keep_*` text. `keep_*` texts are checked against the ad this mission built and the ad that ran, so a second upsert can keep a text the first dropped.
- `[guardrails]` is read from the base run's `workspace.json`, so `mads optimize --guardrails <TOML>` replaces it. `E41` to `E44` are checked in `set_account_plan` next to `E27` (`tools/guardrails.rs`). `E41` is also checked in `prepare`, before the run directory exists: the plan always sums to `budget.daily` and cannot change campaigns outside the run, so no plan could fix it. An outside campaign with no status counts toward the cap. An enabled one with no budget in the reports fails the cap in `prepare` and in `set_account_plan` (`E41`), unless `--pause-outside-run` pauses it, and a plan campaign named like an outside one counts once. A `--guardrails` file with no `[guardrails]` table exits 2, while an empty table means no limits. `mads init --force` drops a kept `max_account_daily` below the new `budget.daily` and keeps the rest of the table. `lock_budget` is `E44`: the budget must equal the current one, and the lock wins over `E42` (one issue for a campaign in both lists) and over `E27` (skipped for it when its budget is known), while `E41` still counts it. `lock_networks` is declarative: Search is always exported as `Google search` (`SEARCH_NETWORKS`) and the plan has no network field. `lock_final_urls` is all or nothing, and a locked URL that is no longer allowed still gets `E07`.
- Ad-level reports were built with no real export. Unverified names: in the Assets report `Field type`/`Tipo de campo`, `Asset status`/`Status do recurso`, `Pinned position`/`Posição fixada`, `Pinned field`/`Campo fixado`; in the Ads report `Ad ID`/`Código do anúncio`/`ID do anúncio`, `Ad strength`/`Eficácia do anúncio`/`Qualidade do anúncio`/`Força do anúncio`, `Headline N`/`Título N`, `Headline N position`/`Posição do título N`, `Description N`/`Descrição N`, `Description N position`/`Posição da descrição N`, `Final URL`/`URL final`. The values `Best`, `Good`, `Low`, `Learning`, `Pending` (and `Melhor`, `Bom`, `Baixo`, `Aprendendo`, `Pendente`) and the ad strengths are also our best knowledge. A missing column reads as empty, so a wrong name means no finding, not a crash. The Editor import columns `Headline N position` and `Description N position` are unverified too. The ad rows that pause an old ad carry no ad id: they repeat its content, since Editor has no other key in an import file. The drive-folders layout pauses no ad.

## Gotchas

- Real runs cost the user's tokens. Never run `claude`, `codex` or `gemini` for real without saying so first. An unisolated `claude -p` loaded 157k tokens (about US$0.63) for one word. The driver's isolation flags keep it near 500 tokens: do not remove them.
- Claude Code needs `ttlMs` and `cacheScope` in the MCP `tools/list` result, and `ENABLE_TOOL_SEARCH=false`. Without them the server shows `connected` and the model sees no tool. `claude --debug-file f` shows why.
- `cargo fmt` reorders imports (edition 2024). Do not patch formatted code with `str.replace`. In Python, `open(p, "w").write(open(p).read())` truncates the file.
- `export` and `--resume` read `workspace.json`, not `input/`.
- Do not commit or push. The user does it.

## Changing things

- New provider, validation rule or tool: follow "Add ..." in `CONTRIBUTING.md` and update the matching pages under `docs/`.
- Prompts live in `crates/mads-core/prompts/`. The plan prompt is `plan/*.md`, put together by `plan_prompt` in `mission.rs`: a section is left out when the run has nothing of its subject. `mission.rs` tests assert the playbook rules: keep them in sync. To judge a prompt change, compare `scripts/prompt-metrics.py` over runs before and after.
- Docs and README: see `.claude/rules/docs.md`.
- CI is one workflow, `.github/workflows/ci.yml` (path filter, gate once, image after the gate). Do not add a second workflow that compiles the workspace again. The image is built by the `Dockerfile`; keep `docs/how-to/run-in-docker.md` in sync.
