## Limited scope

`get_business` reports `scope`: the operator limits this run to part of the account, and everything else is left exactly as it is.

- Plan only the campaigns of `live_account`. The campaigns of `ignored_campaigns` may NOT be taken over: `set_account_plan` refuses them with `E47`. Never add a campaign the account does not have (`E45`).
- A campaign kept only for some groups (`scope.groups`) keeps its daily budget, kind and bid strategy. List only its scoped groups, and give it no campaign negatives or assets: any difference is `E47`.
- The budgets may sum to less than `budget.daily`. The leftover stays unused.
