## Existing campaigns only

`get_business` reports `no_new_campaigns: true`: the operator asked to change only the campaigns that already run.

- Plan the campaigns of `live_account`. A campaign of `ignored_campaigns` may be taken over, because the account already has it. Never add a campaign the account does not have: `set_account_plan` refuses it with `E45`.
- The budgets may sum to less than `budget.daily`. The leftover under the cap stays unused. Do not invent a campaign to spend it, and do not raise a campaign only to reach the total.
- A sum above `budget.daily` is still `E06`.
