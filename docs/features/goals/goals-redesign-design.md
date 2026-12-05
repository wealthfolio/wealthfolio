# Goals: measuring what people actually save

- Date: 2026-11-30
- Status: proposal for discussion, no code
- Base: `main` at `bd517b147`
- Figures in examples are rounded from one real savings account.

## 1. Why goals don't fully work yet

A savings goal's value is the sum of `account value × share %` over its linked
accounts (`compute_goal_value_from_shares` in
`crates/core/src/goals/goals_service.rs`). The projection in
`crates/core/src/planning/save_up.rs` then grows that value with a typed monthly
contribution and an expected return. That model answers one question well: "do I
hold enough on these accounts today?". It cannot answer the questions people set
goals for.

### 1.1 A contribution goal over a period cannot be expressed

"Put 5,000 into my savings account in 2026" is a common goal. One account, from
January 1 to November 30, 2026:

| Measure                                            | Value | Progress            |
| -------------------------------------------------- | ----: | ------------------- |
| Deposits only, withdrawals ignored                 | 6,300 | 126%                |
| Share of balance, 100% of the account (today)      | 9,000 | 180%, shown as 100% |
| Net contributions (in minus out), interest apart   | 1,000 | 20%                 |
| Linear pace expected by November 30 (334/365 days) | 4,575 | 92%                 |

Only the net figure says where the year stands. The two others say the goal is
met when it is one fifth of the way.

### 1.2 Withdrawals lower every goal on the account, silently

The same account dropped from 10,600 to 9,000 in November after two transfers
back to the current account. A goal on 100% of it fell from 81.5% to 69.2%. The
goal shows the drop but not where the money went or what it paid for, and every
other goal on that account drops in the same proportion.

### 1.3 The plan is never compared with what happens

A balance goal on the same account: 13,000 by the end of 2027, 300 a month
planned, 1.4% return. The app shows "on track", with 13,064 projected. The
actual net into the account this year is under 100 a month, and negative over
the last three months. At that pace the goal lands near 80% of its target, which
is "off track". Health follows the typed 300 and never the account, and "on
track" holds by 64 of margin: one skipped month flips it, without warning.

The chart already has a `needed` line (the balance needed on each date to reach
the target with the planned contribution), but it is built from the plan, not
from the account's flows.

### 1.4 Percentages are the wrong unit for overlapping goals

Savings goals share an account by percentage, and together they stop at 100%
(`validate_goal_funding_capacity`). Retirement counts what they leave free
(#2398). A goal on 100% of an account blocks every other savings goal there.
When a balance moves, every percentage must be edited again to keep the same
amounts: discussion #2786 asks for amounts instead, and for a way to spend the
money set aside for a goal.

### 1.5 Goals, budget and spending don't talk to each other

- The budget's savings categories count transfers out of spending accounts. A
  transfer back is neutral and takes no category, so it never lowers a category
  (commit `731bd3ad9`). In November the account above lost 1,600 net while its
  savings category showed 0 saved.
- A goal's planned monthly contribution is typed in the goal, and a savings
  target is typed again in the budget.
- An emergency fund sized on real spending, which Spending already measures,
  cannot be expressed (#1600 links to Finary's Safety Net).

### 1.6 The creation screen picks a picture, not a measure

Five of the six templates (education, home, car, wedding, savings) compute
exactly the same way; only retirement differs. The cards are photographs with a
fixed sepia palette, the only photographs in the app, with a brightness filter
for dark mode, while each template already has a theme icon in
`goal-new-page.tsx`.

### 1.7 What people asked for

| Ref.                         | Ask                                                                                                                                                                                          |
| ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| #338, PR #342                | Count withdrawals in contribution limits. Declined: limits follow tax rules that count deposits only. The contributor then suggested dated goals where withdrawals count, with no follow-up. |
| #235, #922, discussion #1207 | Several goals on one account. Solved for retirement by #2398.                                                                                                                                |
| Discussion #2786             | Amounts instead of percentages; spending money set aside for a goal.                                                                                                                         |
| #1600 (comment), #1749       | An emergency fund like Finary's Safety Net; telling an emergency fund apart from a current account.                                                                                          |
| #2481, #2257, #2308, #2661   | Savings in two places; money back from savings; payroll contributions as savings.                                                                                                            |
| #1534                        | Custom cover images for savings goals (open PR).                                                                                                                                             |

## 2. What already exists

| Need                                                                                      | Where it is                                                                                                                                                                                                                                                                                                                                                                      |
| ----------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| In minus out for a set of accounts over a period, in-scope transfers netted, income apart | `PerformanceServiceTrait::calculate_performance_summary_for_accounts` returns `PerformanceAttribution { contributions, distributions, income }`. On the account above it matches the activities to the cent. Runs off the async workers; `calculate_performance_summary_batch_for_accounts` batches scopes. Rules R2.1 to R2.4 in `docs/architecture/portfolio-engine-rules.md`. |
| Daily balance and flows for a curve                                                       | `ValuationServiceTrait::get_historical_valuations_for_accounts` (`external_inflow_base`, `external_outflow_base`)                                                                                                                                                                                                                                                                |
| Where a transfer went                                                                     | `TransferPairResolution`, `source_group_id`                                                                                                                                                                                                                                                                                                                                      |
| A goal's period                                                                           | `goals.start_date` is stored and synced, but nothing reads it yet                                                                                                                                                                                                                                                                                                                |
| A new plan setting without migration                                                      | The save-up plan's `settings_json` keeps unknown keys (`save_goal_plan_preserves_unknown_frontend_fields`)                                                                                                                                                                                                                                                                       |
| Monthly spending, envelopes                                                               | Spending report, budget rollover (`crates/spending/`)                                                                                                                                                                                                                                                                                                                            |
| Per-activity detail with user exclusions, yearly repeat                                   | Contribution limits (`crates/core/src/limits/`): a model for the UI, not for the calculation                                                                                                                                                                                                                                                                                     |

Constraints a redesign must keep:

- `wealthfolio-spending` depends on `wealthfolio-core`, not the reverse. The
  goal service cannot call the budget or the Spending report; it would read them
  through a trait that spending implements, as `SecretStore` is implemented
  outside core.
- Retirement shares the three tables, the funding shares, the `summary_refresh`
  lock, the savings goals' `monthlyContribution` (shown in the retirement
  overview) and the goal markers on its chart.
- `goals`, `goal_plans` and `goals_allocation` are synced between devices, and
  older versions keep running against newer data.
- Other readers: the dashboard widget, the add-on SDK (`calculateGoalProgress`
  falls back to shares), and the `get_goals` agent tool.

## 3. How other apps handle goals

Read from public documentation on 2026-11-30, not tested.

| App                 | Model                                                                                                                           | Withdrawals                                                                           | Budget                                        |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | --------------------------------------------- |
| Monarch (Goals 3.0) | Save up goals: target, date, planned monthly amount; amounts allocated from accounts. Pay down goals: every debt automatically. | Explicit moves out of a goal; transactions can be linked to a goal.                   | The planned amount is a budget line.          |
| Quicken Simplifi    | An amount set aside in an account; its available balance drops accordingly.                                                     | Asks why: spent on the goal, used for something unexpected, or moved to another goal. | Goals sit in the spending plan.               |
| Copilot Money       | Accounts and transactions linked to a goal.                                                                                     | Spending lowers progress; "ready to spend" state; reactivates below target.           | Saved this month against required this month. |
| YNAB                | Category targets: savings balance, monthly builder, needed for spending; categories paired with an account.                     | Spending from the category lowers it.                                                 | Goals are the budget.                         |
| Firefly III         | Piggy banks: a label on part of an account's balance.                                                                           | A transfer out of the linked account debits the piggy bank.                           | No.                                           |
| Finary              | Goals linked to real assets, required return, monthly goals. Safety Net: detected monthly expenses × N months (6 by default).   | Not documented.                                                                       | No.                                           |
| ProjectionLab       | Long-term plan with milestones.                                                                                                 | Not applicable.                                                                       | Actual progress drawn over the plan.          |

What this shows:

- None of them measures net contributions over a period: they all measure a
  balance (allocated, set aside, or in an envelope). Step 1 fills a real gap.
- Plan against actual exists in Copilot and ProjectionLab, and is what 1.3
  lacks.
- Simplifi's three reasons are a light way to say what a withdrawal served.
- Monarch and Simplifi allocate amounts, not percentages.
- YNAB, Actual and Lunch Money keep yearly envelopes in the budget, which fits
  budget rollover here.

## 4. Proposal

Small steps, each its own PR, each usable alone.

### Step 1: a measure on save-up goals, and the actual pace

The save-up plan gets a `measure` setting:

- `balance_share`: today's behaviour, and the default when the key is missing,
  so existing goals don't change.
- `net_contributions`: in minus out on the linked accounts between `start_date`
  and `target_date`, with interest and gains shown apart.

In `net_contributions` mode the linked accounts define the scope, the editor
hides the percentage, and the goal sets nothing aside: it leaves account
capacity and the retirement cap. Undetermined flows (a holdings account, a
missing FX rate) make the goal not applicable, as a missing valuation does
today.

For every save-up goal, whatever its measure:

- the detail shows deposited, withdrawn and net since `start_date` (set at
  creation), next to the planned monthly amount;
- a projection at the actual pace sits beside the planned one, and a curve draws
  the balance or the cumulative net against the expected pace;
- each withdrawal in the period shows its receiving account when the transfer is
  linked, and its notes.

Architecture impact:

- No migration: `measure` lives in the plan's JSON and the period uses existing
  columns.
- Logic stays in the core goal service, which gets the performance and valuation
  services through `GoalValuationServices`. No network call, no provider.
- Refresh paths are unchanged (end of a portfolio job, after a save). The
  refresh after a save now runs the engine on the goal's scope; its cost needs
  measuring, and the batch call exists.
- Retirement: unchanged for balance goals; flow goals leave the shared capacity.
- Older synced devices ignore `measure`: they show a share of the balance, write
  that summary back, and may reject saves that count a flow goal's shares. That
  needs a release note, as #2398 had.

### Step 2: a reason for a withdrawal

When money leaves a goal's accounts, the user can say in one click whether it
was spent on the goal, used for something unexpected, or moved to another goal.
Unanswered withdrawals still count, with step 1's context. This stores the
user's answer, otherwise it is lost at the next refresh; a small table or a
field in the activity's metadata, to agree on before writing it.

### Step 3: amounts instead of percentages

A goal sets aside an amount on an account. A withdrawal lowers the free money
first, and lowers a goal only when the user says so (step 2). This changes the
retirement sharing rule from #2398 (retirement would count the balance minus the
amounts set aside), the funding editor, and what the add-on SDK reads, so it
needs a migration and its own agreement.

### Step 4: planned contributions in the budget

A goal's planned monthly amount appears as a line in the budget's Savings group,
as in Monarch, so the same amount is not typed twice. Budget stays monthly cash
flow: it shows the line, the goal keeps the plan.

### Later

- Emergency fund as N months of real spending (#1600), read from Spending
  through a trait.
- Yearly envelopes: budget rollover may already serve them better than goals.
- Debts as goals, from the loan engine.
- The creation screen: choose what the goal measures, with theme icons; the
  photo becomes an optional cover, which fits #1534.
- Following accounts in the budget: a savings category linked to its accounts
  would let money back from them lower it, as long as an account feeds one
  category.

## 5. Questions

1. Is "net contributions, in-scope transfers netted, interest and gains apart"
   the right definition of a contribution goal?
2. Free `start_date` to `target_date`, or calendar year by default with a yearly
   repeat like contribution limits?
3. Should a flow goal stay outside account capacity and the retirement cap?
4. Should its planned monthly amount still show in the retirement overview?
5. Should a balance goal's health follow the plan, the actual pace, or the more
   cautious of the two?
6. Holdings accounts in flow mode: refuse them, or mark the result as estimated?
7. Transfers through a current account (savings to current to another savings
   account) are two unlinked pairs and read as a withdrawal then a deposit
   (#1362). Accept that for now?
8. Where should a withdrawal's reason live (step 2)?
9. Yearly envelopes: budget rollover, or goals?

## 6. Checks for step 1

- Core: net equals in minus out; a transfer between two in-scope accounts is
  neutral; a transfer to outside counts; interest is returned but not counted;
  period bounds in the user's time zone; a flow goal takes no capacity and no
  retirement cap; a plan without `measure` gives today's result; a missing FX
  rate or a holdings account makes only that goal not applicable.
- Invariants: no provider call during a refresh (extend
  `summary_valuations_isolate_unrelated_missing_fx_without_provider_fetches`);
  history reads stay off the async workers.
- Frontend: the editor hides percentages in flow mode; the detail shows the
  figures and the curve; every locale; `?dir=rtl`.
- Wiring: if only the `SaveUpOverview` DTO grows, no new command; otherwise the
  adapter parity test and both runtimes.
- The cost of the refresh after a save with several flow goals.
