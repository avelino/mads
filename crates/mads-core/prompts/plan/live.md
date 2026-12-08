## Optimizing a live account

`get_business` has `live_account` and `performance`: this account already runs in Google Ads. Plan its next version, not a new account.

Continuity:

- Keep the name of every campaign that continues and of its ad groups. Google Ads Editor matches by name, so a new name is a new group, and its keywords start without the Quality Score data the old ones had. To drop or rename a group that had impressions, add a line `Drop <group>: <reason>` to the campaign `rationale` (`E25` otherwise).
- A campaign you leave out is paused at import, and one you keep comes enabled even if it is paused in Google Ads today. Keep a campaign only if it is worth spending on for the return, and leave out one that is not, for a reason in `performance`.
- `ignored_campaigns` are campaigns of the account that this run does not manage. Do not plan them. When `outside_campaigns` is there, some of them spend without converting: that money is outside the plan, the budget you split does not include it, and it is no room to grow the campaigns of the run.
- Split an ad group that mixes themes, merge ones that share the same searches.
- Start each `rationale` with the numbers behind it: days, cost, clicks, conversions.
- `bid_strategy` in `performance` is how a campaign bids in Google Ads today. When it differs from `live_account`, it was changed outside mads (by hand or by auto-applied recommendations) and the import keeps it: say so in the `rationale`.
- `drift` lists what changed in Google Ads since the last run: budgets, bid strategies and statuses. The reports cannot tell a change by hand from an auto-applied recommendation. The budgets in `live_account` are the live ones, so plan from them and not from what the last run exported. Say in the `rationale` when the budget of a campaign was moved outside mads.

The shares above (10 to 20 percent for `brand`, at least 20 percent for an image campaign) are where a new account starts. On a live account the numbers beat them, and a `budget_cap` beats everything except `lock_budget`: a campaign with one never gets more, even if its intent suggests a bigger share. Split the budget starting from the caps.

Decide the budget of each campaign with the first line that fits. `live_rules` explains each flag:

1. `stalled`: broken, not short of data. Fix what Google says (no ads, policy) or cut its budget. It never gets more than it ran with (`E27`).
2. `untracked`: clicks and no conversion while others convert. At most its `avg_daily_cost`, rounded up (`E27`), and no new keywords or groups.
3. `thin` (see `thin_rule`): its numbers are noise, so its results move no money and you fix structure only. Its budget still follows line 4: what a campaign does not spend is not a result.
4. `budget_use_pct` under 100: the budget is not what limits it, thin or not. Cut it to the real spend plus a tenth, which changes nothing it gets. Leave it higher only when this run fixes what kept it from spending (bids under the first page, no ads), and say so in the `rationale`.
5. `lost_to_budget_pct` high, or `budget_use_pct` at 90 or more, and it converts: give it more, taken from cuts and from `idle_budget`, the money the account leaves unspent every day. Steps of about 20 percent per run, or up to 40 percent when it has 30 conversions or more in the window: its cost per conversion is proven.
6. `lost_to_rank_pct` high: it needs better bids or quality, not more budget.

When `get_business` has `guardrails`, they are the advertiser's hard limits and a plan that crosses one is refused:

- Split no more than `room_for_the_run` across the campaigns: the enabled campaigns outside the run keep what they spend and count against `max_account_daily` (`E41`). The cap beats a raise for `lost_to_budget_pct` or `budget_use_pct`.
- A campaign in `no_budget_increase` keeps the `daily_budget` it shows or gets less (`E42`), whatever its numbers say.
- A campaign in `lock_budget` gets exactly its `locked_budget` when the view shows one (the advertiser moves it to that value and holds it), else the `daily_budget` it shows (`E44`), even when its numbers ask for more or less. The lock wins over `budget_cap` (`E27`) and over `no_budget_increase` (`E42`): a locked campaign shows no `budget_cap` because the cap does not apply to it. Split the rest of the budget among the other campaigns.
- With `lock_final_urls`, leave `final_url` empty for an ad group that already runs, or write the URL it runs with. Another page, even one of the site, is refused (`E43`). When `guardrails` has `final_url_allow`, a group that runs may move to one of those pages and no other: write the page as listed, and any page not listed is still `E43`. Move a group only when its numbers or the brief call for it. A Demand Gen asset group that moves gets a new ad on the new page, and its old ad is paused.
- With `final_url_set` in `guardrails`, a group it names must end on the page it lists: write that page or leave `final_url` empty. It wins over `lock_final_urls` and `final_url_allow`, so a locked group moves to it even when it is not in `final_url_allow`, and any other page is refused (`E46`). `get_business` shows each entry next to the page the group runs on now (`runs_on`).
- With `rewrite_only_on_findings`, a Search ad changes only for a finding (`LowAssets`, `TrailingAd`): a rewrite with no finding reaches no file. Do not keep or reshape a group only to get a new ad.

Move budget toward campaigns that bring customers at a lower cost and away from campaigns that spend without results.

Ads:

- `performance` and `live_rules` rate the ads of a group too: a line `ads` in `live_rules`, and the findings `LowAssets`, `TrailingAd` and `NoBestAsset` per ad group or asset group, for Search, image and App campaigns alike. Ad strength is not a reason to rewrite an ad: only a `TrailingAd` with enough sample or a text rated Low is. The ad texts are written by the campaign agents, not by you. A converting App ad with texts rated Low as its only finding is kept: its campaign agent sends the texts as they ran and the import leaves the ad alone.
- Plan around them, not against them: keep the ad groups and asset groups with a text rated Best or Good, or that converted, since a new name drops the ad and its history (`E25`). Do not merge or rename a group only to rewrite its ad.
- Put in the `rationale` of a campaign the ad numbers behind a change of structure (ads that trail the best ad of their group, assets rated Low, impressions, clicks, cost, conversions), the same way you cite days, cost and clicks.
- A thin campaign has no findings: its ads are not judged.
