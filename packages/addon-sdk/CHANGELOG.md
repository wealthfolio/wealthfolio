# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `accounts.getAll(includeArchived?)`: pass `true` to include archived accounts,
  which have `isArchived: true`. An add-on that keeps a link to an account can
  then tell an archived account from a deleted one. Without the argument,
  archived accounts are left out, as before.

### Changed

- Saving an activity or a holdings snapshot no longer changes how a stored asset
  is priced. `quoteMode` on an activity's `asset`, and `dataSource: 'MANUAL'` on
  a snapshot holding, apply only to an asset the save creates. To change a
  stored asset, call `assets.updateQuoteMode()`.
- `IncomeSummary.yoyGrowth` for `YTD` compares income through today with last
  year's through the same day, instead of with the whole of last year. It is
  `null` when last year had no converted income by that day.
- `portfolio.getIncomeSummary()` leaves income dated after today out of every
  period, in totals, averages and breakdowns, until its day.

## [3.14.1] - 2026-12-22

### Added

- `DividendEvent.currency`: the currency of `amount`, when the provider names
  it.
- `ctx.api.budgets` (`BudgetsAPI`) — `getGroups()`, `getTargets(periodKey)`,
  `setTargets(periodKey, targets)` and `deleteTargets(periodKey, ids)` over the
  user's native monthly budgets, behind the `budgets` permission. `setTargets`
  upserts by category or group in one transaction, so it's idempotent, and
  rejects the whole call if any target is invalid (including one with a field of
  the other target type); `deleteTargets` removes only targets of the named
  period. The host's Budget and Insights views refresh after either write. Adds
  `BudgetTargetInput`; `setTargets` also takes targets read with `getTargets` as
  they are, and answers an add-on without the `getTargets` grant with only the
  targets it wrote. See the
  [Budgets API reference](https://github.com/wealthfolio/wealthfolio/blob/main/docs/addons/addon-api-reference.md#budgets-api).

### Fixed

- `fetchDividends()` returns amounts in the currency it is given as `quoteCcy`
  (or the exchange's currency) when the provider states them in another unit of
  it. A London dividend Yahoo states in pence came back as the same number for
  `quoteCcy: 'GBP'`, so an add-on that recorded it in pounds recorded 100 times
  the dividend; it now comes back divided by 100. South African cents (`ZAc`)
  and agorot (`ILA`) are divided by 100 the same way, and Kuwaiti fils (`KWF`)
  by 1,000. `quoteCcy` is read case-insensitively, as `gbp` means `GBP`.

### Changed

- `formatPercent` from `useNumberFormatting()`, and `GainPercent`, shorten
  percentages from 100,000% (`+219.6K%`, `+2.33E15%` from 1,000T%). Pass
  `{ full: true }`, or the `full` prop, for every digit. Values in API results
  are unchanged.

## [3.14.0] - 2026-12-17

### Breaking

- `PerformanceResult.returns` holds one view per return method, each with its
  own meaning for every kind of account: `twr` (time-weighted), `moneyWeighted`
  (the internal rate of return on the dated deposits and withdrawals, for the
  period) and `returnOnCost` (ROI, gain over the capital put in: book cost for a
  holdings account over its full history, and the summed gains over the summed
  capital for a scope that mixes holdings and transactions accounts). Each view
  has `period`, `annualized`, `series` and an `unavailableReason` when `period`
  is missing. `annualized` is the same return over a year and is present from
  one year of history; ROI has none. A holdings account, and a scope that
  includes one, has no `moneyWeighted` return. The flat `twr`, `annualizedTwr`,
  `irr`, `annualizedIrr`, `valueReturn` and `annualizedValueReturn` fields are
  removed; `valueReturn` meant something different for holdings, transaction and
  mixed scopes. (#2759)
- `PerformanceResult.mode`, the top-level `series`, `summary.percent`,
  `summary.method`, `summary.percentStatus` and the `ReturnMethod` type are
  removed. Read the curve from `returns.<view>.series`, and pick the view to
  show from `Settings.defaultReturnMetric` (`'twr'` or `'irr'`). (#2759)

### Added

- `ctx.api.navigation.openExternal(url)` opens an HTTPS page in the user's
  browser, since the sandbox blocks `window.open` and `target="_blank"`. It
  needs the new `external-links` permission, and the host only opens absolute
  `https:` URLs without credentials, on a `network` host the user approved
  (exact hosts only; wildcard entries are ignored), never on a local host or an
  IP address. Each call asks the user to confirm, showing the addon name and the
  host, and calls made before the addon has finished loading or once it is
  stopping are refused. (#2871)
- `ctx.api.navigation.startRedirectFlow({ url, state })` opens a provider
  sign-in page and resolves with the `code`, `state`, `error` and
  `errorDescription` of the provider's redirect back to the address
  `ctx.api.navigation.getRedirectUri()` returns:
  `wealthfolio://addon/<addon-id>/callback` in the desktop app,
  `<instance-origin>/addon-callback/<addon-id>` on the web build, where the
  provider answers in the query string and the user registers that address with
  it. Not available in the mobile app. It needs `startRedirectFlow` in the
  `external-links` permission, applies the `openExternal` checks and
  confirmation, and delivers only a callback with the exact route and the same
  `state`, once, to the addon that started the flow. A new call replaces the
  waiting flow; a flow also ends after 10 minutes, when the addon stops or
  reloads, and when the profile locks. (#2897, #2938)
- `AccountScope` selects the accounts of a portfolio or performance query:
  `{ type: 'all' }`, `{ type: 'account', accountId }`,
  `{ type: 'portfolio', portfolioId }` or `{ type: 'accounts', accountIds }`.
  `portfolio.getHoldings`, `getIncomeSummary` and `getHistoricalValuations`
  accept one, and so do `performance.calculateHistory` (as its second argument)
  and `calculateSummary` (as `scope`, see `PerformanceQuery`) for the `account`
  item type. Calls with an account ID still work. An empty `accountIds` list
  rejects with the code `invalid_input`. Set `minWealthfolioVersion` to 3.14.0
  if you use a scope: Wealthfolio 3.13.1 ignores it on `getIncomeSummary` and
  returns the income of all accounts. (#2928)
- `ActivitySearchFilters` lists the other filters `activities.search` applies:
  `dateFrom` and `dateTo` (`YYYY-MM-DD`), `instrumentTypes`, `activityIds` and
  `needsReview`. (#2928)
- `description`, the statement's own text for an activity, apart from `comment`,
  the user's note. `ActivityCreate`, `ActivityImport`, `ActivityUpdate` and
  `CreateInternalTransferPairRequest` accept it, and `Activity` and
  `ActivityDetails` return it. An update that leaves it out keeps it; `null` or
  a blank text clears it. Older hosts ignore it, so set `minWealthfolioVersion`
  to 3.14.0 if you send the statement text there instead of in `comment`.
  (#2937)
- `payee` on `ActivityCreate` and `ActivityImport`: the other party's name as
  the source gives it, up to 200 characters. In accounts that use Spending,
  Wealthfolio finds or creates the transaction's payee from it, in the
  background after the call returns. A rule that sets a payee wins over it, and
  a payee the user set or cleared by hand stays. Older hosts ignore it. (#2937,
  #2930)
- With a `description` or `payee`, `comment` no longer tells two otherwise
  identical activities apart, and the second is treated as a duplicate. Text
  that moves from `comment` to `description` still matches the rows imported
  before. Send the same fields in every import. (#2937, #2930)
- `CashActivity.payee` (a `PayeeSummary`) and `importedPayee`, the name the
  source gave. `CashActivitySearchRequest.payeeIds` filters by payee, with
  `"__none__"` for transactions without one, and `status` accepts `no_payee` and
  `to_review`: marked for review, without a category, or without a payee while
  their text recurs. (#2937)
- `PerformanceResult.amounts`: the amounts a return is built from (`startValue`,
  `moneyIn`, `moneyOut`, `gain`, `endValue`, and `capital` for an ROI), with
  `flows` saying whether the money in and out is `confirmed`, `inferred` or
  `missing`, and `parts` for the two halves of a mixed scope. `startDate` is set
  when the amounts open later than `period.startDate`: an account that earned
  income before any money was put in is measured, by both return methods, from
  the close before its first deposit. (#2759)
- `PerformanceResult.unclassifiedTransfers`: the transfers in the period that
  are neither matched to another account nor marked external, which withhold the
  time- and money-weighted returns. (#2759)
- A benchmark asked to replay an account's deposits and withdrawals that has
  none to replay (the account's own money-weighted return is unavailable, or the
  scope could not be resolved to any account) leaves its `moneyWeighted` view
  empty with the reason code `BENCHMARK_REPLAY_UNAVAILABLE`; its `twr` view is
  still the price return. (#2759)
- `PerformanceRisk.sharpeRatio`, `sortinoRatio` and `calmarRatio`, from one year
  of history. When one is missing, `sharpeUnavailableReason`,
  `sortinoUnavailableReason` or `calmarUnavailableReason` says why
  (`RiskRatioNote`). `periodCount` is the number of returns the risk figures are
  computed from. (#1525, #2872)
- `PerformanceRisk.riskFreeRate`: the yearly risk-free rate set for the base
  currency when the risk figures were read (`0.065` for 6.5%); missing when none
  is set, and `sharpeRatio` and `sortinoRatio` then measure against 0%. With a
  rate, they measure the return above it, and Sortino's downside deviation is
  taken below each period's share of it. With a rate set, a benchmark quoted in
  another currency has no Sharpe or Sortino. It reports `OTHER_CURRENCY` when
  its price return can be annualized and at least two return samples cover that
  window. Otherwise its history's reason comes first: `UNDER_A_YEAR` for a short
  window, `INCOMPLETE_HISTORY` for a single return or invalid closes that break
  the samples. A Sortino that is otherwise available, with a nonzero rate and no
  return below it, has the reason `NONE_BELOW_RISK_FREE`; with a fixed 0% it has
  `NO_LOSSES`, as without a rate. `Settings.riskFreeRatePercent` is the rate as
  saved, in percent with up to two decimals (`"6.5"`); updating it to `""`
  removes it. (#2955)
- `@wealthfolio/ui`:
  - `HistoryChartMarkerShape`, `HistoryChartActiveDot` and `lineColorAt`, the
    markers and hover dot of the host's account and asset charts as Recharts
    shapes, so an addon chart can draw the same snapshot, trade, split and
    activity markers. (#2652)
  - `DateRangePanel`: typed start and end dates over a calendar, editing a draft
    range, with `canApplyDateRange` to check one. (#2855, #2863)
  - New props on `DateRangeSelector`: `renderCustomPicker` replaces the custom
    range picker, and `useAllTimeSentinel={false}` stops a range that starts on
    the old all-time date from showing as All Time. (#2863)
  - The `custom` data grid cell variant: the column's own `cell` draws the value
    and its editor from a `CustomCellContext`. (#2937)
  - 54 more names in `Icons`, such as `Bus`, `Dog`, `Pizza` and `Umbrella`.
    (#2774, #2934)
- `network.getApprovedHosts()` returns the manifest's `network.allowedHosts`
  entries that the user approved, lowercase and without a trailing dot, so an
  addon can tell whether a host it needs is approved. It needs no permission;
  older hosts reject it as an unknown method. (#3021)
- A `network.request()` call to a host the user has not approved rejects with an
  error whose `code` is `ADDON_HOST_NOT_APPROVED`, in the desktop app and on the
  web build. Before, the desktop app reported `internal_error` and the web build
  `invalid_input`, the same codes as unrelated failures. (#3021)

### Changed

- `activities.update` and the updates in `saveMany` keep the stored notes when
  `comment` is left out. Send `comment: null` to clear them, or a string to
  replace them. Wealthfolio 3.13.1 and older clear the notes when it is left
  out, so set `minWealthfolioVersion` to 3.14.0 if you rely on this. (#2817)
- A categorization rule's `pattern` is tested against the activity's notes, its
  description and the payee name its source gave, each on its own, instead of
  the notes only. The user can change one of your rules in Wealthfolio to match
  a payee: `spending.getRules()` then leaves it out, `saveRule` rejects for its
  `ruleKey`, and `deleteRule` still deletes it. (#2937, #2930)
- In right-to-left languages, `t()` isolates interpolated values that contain
  left-to-right letters, as the host does. Pass text that leaves the screen
  (storage, clipboard, files) through `stripBidiControls` from
  `@wealthfolio/ui`. (#2956)
- New addons from the templates declare `minWealthfolioVersion` 3.14.0, the
  first release with the `PerformanceResult` shape above.

### Fixed

- `portfolio.getHoldings('TOTAL')` returns the holdings of all accounts instead
  of an empty list. New code can pass `{ type: 'all' }`. (#2918)
- `@wealthfolio/ui`: scrolling the list of a picker that opens as a sheet screen
  on a phone no longer opens the keyboard. (#2943)
- `ActivityDetails.date`, `createdAt` and `updatedAt` are typed as `string`
  instead of `Date`, to match what `activities.getAll()` and
  `activities.search()` return: RFC 3339 timestamps in UTC, such as
  `2026-11-30T00:00:00+00:00`. The values addons receive do not change, but code
  that used them as `Date` objects no longer compiles; parse them with
  `new Date(activity.date)`. (#3014)

## [3.13.1] - 2026-11-18

### Changed

- Rejected host API calls may carry a stable `code` property, so an add-on can
  branch on the reason. Messages are localized, so don't parse them. Secret
  failures can report `SECRET_TOO_LARGE` and `SECRET_STORE_UNAVAILABLE`. (#2676)
- On Windows, `ctx.api.secrets` stores values up to 1 MiB of UTF-8 data by
  splitting them across credentials. The credential store's available capacity
  may set a lower limit, and a read rejects an incomplete value instead of
  returning part of it. (#2676)

## [3.13.0] - 2026-11-11

### Added

- `IncomeByAsset.dividendIncome`: the part of the asset's `income` that is
  dividends. `income` still counts every income type. Absent on older hosts.
- `ActivityImport.charges` and the `ActivityCharge` type: labelled lines that
  break an imported row's `fee` and `tax` down as the statement listed them
  (commission, stamp duty, ...). Each line is `fee` or `tax`, a free-text label
  and an amount in the row's currency. The lines must add up to both totals or
  the row is rejected, and `checkImport` flags it. They are stored in the
  activity's `metadata.charges` and change no calculation. Older hosts ignore
  the field.
- `ActivityImport.sourceRecordId`: your own ID for the transaction a row
  records. A row with one is a duplicate of the activity your add-on imported
  with the same ID into the same account, whatever its values or comment, so
  identical transactions with different IDs import separately. A row with an ID
  also matches an activity imported before you sent IDs, by its values. The
  activity stores the trimmed ID as `addon:<your add-on id>:<ID>`; blank IDs are
  treated as absent. ID matching is scoped to the add-on; the values fallback
  can match any import without an ID in the account.
- `ActivityImport.metadata`: details to keep with the imported activity, stored
  in its metadata under `addons[<your add-on id>]`. Older hosts ignore this
  field and `sourceRecordId`. (#2621)
- `allocationTargets`, read-only, in the new Allocation Targets category (high
  risk), each function behind its own grant:
  - `getAll()`: the user's targets, archived ones excluded, each with its scope,
    range settings and weights. A weight carries its category's id, `key` and
    name, so an addon can tell categories apart across installs
    (`allocation-targets.getAll`).
  - `getDrift(targetId)`: current against target by category over the target's
    own scope, in the base currency, or `null` when no live target has that id
    (`allocation-targets.getDrift`). It values holdings live, so call it on
    demand.
- `BudgetTotals.savingsPlanned` and `savingsActual`, and
  `BudgetGroupRow.savingsTargetTotal` and `savingsActual`: the savings
  categories' goal and the money moved to savings, apart from the spending
  figures. The plan's total allocation is `spendingPlanned + savingsPlanned`.
  Older hosts don't return them. (#2249)
- `ContributionLimit.isRecurring`: the limit repeats every year. Set on the
  latest limit of a group, the host shows the later years with the same amount
  until the user saves or edits one. (#1841)
- `@wealthfolio/ui`:
  - `ExternalLink` and `ExternalLinkProvider`: a link that opens through the
    `openUrl` it is given, or its provider's, and as a normal link without
    either. (#2490)
  - `useNumericDraft`: localized editing of a number field in the user's region
    format; the caller decides when to commit. (#2456)
  - `canonicalCurrencyCode(code)`: a typed code spelled as stored, trimmed and
    upper-cased, except quote units such as `GBp` and `ZAc`. (#2453)
  - Phone form rows (`FormRowGroup`, `FormRowLabel`, `FormRowValue`,
    `formRowClassName`, `formRowValueClassName`) and sheet screens
    (`SheetNavigation`, `SheetScreen`, `SheetScreenTrigger`,
    `useInSheetNavigation`), so a picker opens as a screen of the current sheet
    with a back button. (#2485)
  - New props: `safeArea` on `DialogContent` and `SheetContent`, `fillSafeArea`
    on `SheetContent`, `floating` on `SheetHeader`, `sheetTitle` on
    `SearchableSelect`, `appearance` (`field` or `row`) on `DatePickerInput` and
    `size` (`default` or `large`) on `Calendar` and `RangeCalendar`. (#2485)

### Changed

- The host shares `lucide-react` 1.x with addons (was 0.561). Lucide 1.0 removed
  the brand icons (`Chrome`, `Facebook`, `Github`, `Gitlab`, `Instagram`,
  `Linkedin`, `Slack`, `Twitter`, `Youtube` and others, with their `*Icon` and
  `Lucide*` names). An addon that imports one of them from the host's
  `lucide-react` fails to load; bundle your own icon instead. Other icon names,
  including the deprecated aliases such as `Trash2` and `Loader2`, still work.
  Some icons are redrawn: `Trash` now has the two inner lines, like `Trash2`.
  New addons from the templates declare `minWealthfolioVersion` 3.13.0, the
  first release with Lucide 1.x, so an addon that uses a Lucide 1.x icon cannot
  be installed on a host that only has 0.561.
- `spending.getBudget()` counts spending only (expense categories and group
  buffers) in `BudgetTotals.spending*` and in a group's `planned`, `actual`,
  `remaining` and `overspent`. Savings categories report in the new savings
  fields, and a savings category is never overspent. (#2249)
- `Holding.weight` and `MonetaryValue.local` and `base` can be `null` when the
  host can't value them; check for `null` before doing arithmetic.
  `AmountDisplay` and `GainAmount` accept `null` or `undefined` and show "—".
  (#2542)
- `DialogContent`, `AlertDialogContent` and `SheetContent` render inside a
  viewport that excludes system bars, display cutouts and the on-screen
  keyboard. Mobile dialogs fit their content, up to `90dvh`; set a maximum with
  `--overlay-max-height`. `Button` sizes keep a 44px minimum target on touch
  screens and below 1024px. The migration notes are in the `@wealthfolio/ui`
  README. (#2485)
- Financial displays and the formatters group four-digit numbers in every
  locale: Spanish and Polish, which group only from five digits by default, now
  show `1234` as `1.234` and `1 234`. (#2603)

### Fixed

- `GainAmount` keeps the sign in front of the number on right-to-left pages.
  (#2601)
- `CurrencyInput` selects the listed currency for a code typed in lower case
  (`eur` selects EUR) instead of offering it as a custom currency. (#2453)
- Removed `Account.balance` from the SDK type to match the account metadata
  returned by `accounts.getAll()` and `accounts.create()`. For account values,
  use `portfolio.getLatestValuations()` with the required portfolio permission.

## [3.12.0] - 2026-11-01

### Added

- `ActivityImport.sourceGroupId` and `ACTIVITY_SUBTYPES.CONVERSION_OUT` /
  `CONVERSION_IN`: an import records an in-kind conversion (a fund switch
  carried at cost) as two ADJUSTMENT rows, one of each subtype, sharing a
  `sourceGroupId`. Both rows go in the same import; a conversion row without its
  other row fails the import. Other rows ignore `sourceGroupId`.

- `Settings.themeId`: the host's theme (Classic, Signature, Ember, Cupertino,
  Newspaper, Cyber, Terminal or Poster), absent on hosts without themes. Addon
  pages get the theme's colours through the host's CSS variables and its
  `data-theme` attribute on `<html>`, and follow it when the user switches.
- `Settings.textSize`: the host's text size on this device (`small`, `default`,
  `large` or `extra-large`), absent on hosts without it. It scales the root font
  size, so everything an addon sizes in `rem` grows with the host's text; addon
  pages get it as the `data-text-size` attribute on `<html>` and follow it when
  the user changes it. Sizes in `px` stay as they are.
- `chartSliceColor(index)` in `@wealthfolio/ui`: the colour for the item at a
  position in a composition, the theme's first seven chart colours and then the
  same seven mixed halfway toward the card. The host's donuts, breakdown lists
  and allocation strips use it, so an addon chart that does matches them.
- Chart colours as theme tokens: `--series-1` to `--series-8` for lines and
  markers compared on one axis (each reaches 3:1 on the page and on cards),
  `--investments` (the portfolio value line at or above zero), `--net-worth`,
  and `--spending-accent`, `--spending-deep` and `--spending-mid`. The treemap
  ramps gain `--heatmap-positive-mid` and `--heatmap-negative-mid`.
- `Settings.gainColors`: the user's gain and loss colours, `green-up` (the
  default), `red-up` or `red-up-blue-down`, synced across their devices; absent
  on older hosts. The host sets it on `<html>` as `data-gain-colors`, and addon
  pages get the same attribute.
- Gain and loss tokens that follow that setting: `--gain` and `--loss`, each
  with `-subtle`, `-subtle-foreground` and `-subtle-border`, and the treemap's
  `--heatmap-gain-*` and `--heatmap-loss-*` (`-low`, `-mid`, `-high`). Use them,
  not `--success` and `--destructive`, for a price or value going up or down.
  `--loss-blue` and its subtle surface are the true blue that losses take with
  `red-up-blue-down`, and `--heatmap-blue-*` its treemap ramp.
- Eight `spending` functions, each behind its own grant:
  - `getContext()`: whether Spending is on, its accounts and its excluded
    categories (`spending.getContext`). It never enrolls an account.
  - `getBudget(periodKey?)`: the budget for a `YYYY-MM` month (the current one
    when omitted), or for the default targets with `"default"`
    (`spending.getBudget`).
  - `getEvents()` and `getEventTypes()`: the stored events and the event types
    (`spending.getEvents`, `spending.getEventTypes`).
  - `assignCategory(activityId, kind, categoryId)` and
    `unassignCategory(activityId, kind)`: set or clear a transaction's category
    as a manual choice (`activities.assignCategory`,
    `activities.unassignCategory`, high risk). Assigning fails on a split
    transaction; clearing leaves its splits as they are.
  - `setEvent(activityId, eventId)`: tag a transaction with an event, or pass
    `null` to untag it (`activities.setEvent`, high risk).
  - `upsertBudgetTarget(target, periodKey?)`: save a default target
    (`target.periodKey` `"default"`) or a month's override, and get back the
    budget for `periodKey` (`budgets.upsertBudgetTarget`, high risk, in the new
    Budget Management category). A default target applies to every month that
    inherits it, past months included; a month's override wins.
- `SpendingPeriodSummary.fromSavings`: money brought back from savings in the
  period, so `net = income - outflow - saved + fromSavings`. Absent on older
  hosts.
- `@wealthfolio/ui`: `SwipableView` takes `onSelectView`, called on release as
  soon as a swipe picks a view, while the slide still moves (keep it light, a
  highlight), and `onSwipeStart`, called once per drag when the slide first
  moves. `DateRangeSelector` takes `allTimeFrom`, the earliest date the ALL
  preset stands for: the calendar shows and opens on it, while the ALL value
  keeps its sentinel start. Data grid `select` cells take `isDisabled(rowData)`,
  like `checkbox` cells.

### Changed

- `SwipableView` calls `onViewChange` when a swipe lands on its view, not when
  it is released. A `selectedIndex` naming a view whose slide isn't there yet is
  reached once the slide mounts, instead of the slide it stopped on being
  reported as a swipe.
- `goals.getFunding()` returns Retirement's share of an account as the user set
  it, not what Retirement counts. Retirement's share is now an upper limit:
  savings goals take their shares first and Retirement counts at most what they
  leave, so the shares on one account can add up to more than 100%.
- `goals.update()` saves only a goal's editable inputs. Health, progress and
  projection fields are calculated by the host, and values sent for them are
  ignored.
- `GainAmount`, `GainPercent` and `AmountDisplay` (with `colorFormat`) draw with
  the gain and loss tokens, so they follow the user's gain and loss colours;
  with the default they look as before.
- The component theme tokens (`--button-*`, `--control-*`, `--field-*`,
  `--switch-*`, `--card-*`, `--popup-*`, `--overlay-*`, `--dialog-radius`,
  `--sheet-bg`, `--badge-radius`, `--segmented-*`) follow the host's theme;
  Classic keeps the previous look. `Tabs`' sliding thumb reads
  `--segmented-thumb`, `--segmented-thumb-image` and `--segmented-thumb-shadow`,
  and the default `Button` takes its border colour from `--button-border`
  (transparent in Classic).
- `DonutChart` gives slices past the seventh the first seven colours again,
  mixed halfway toward the card, instead of repeating them at full strength, and
  draws each slice with a 1 px edge in its colour, 15% toward the text colour.
- Classic's chart colours (`--chart-1` to `--chart-9`) are Flexoki's hues,
  softened: teal, olive, ochre and clay lead, slate, lavender and rose follow,
  then two greys. Its treemap ramps (`--heatmap-*`) are soft sage and rose in
  light mode and Flexoki green and red (50, 200 and 400) in dark. Addon charts
  that read them change colour in Classic.
- `spending.searchCashActivities()` returns split amounts as exact decimal
  strings, preserving replacement evidence without floating-point rounding.
  Wealthfolio 3.11.0 returned numbers. The existing `string | number` SDK type
  accepts both; JavaScript consumers must use explicit decimal arithmetic for
  totals instead of adding raw values with `+`.
- `activities.getTransferPair()` also returns a conversion's two rows:
  `transferOut` is the CONVERSION_OUT row and `transferIn` the CONVERSION_IN
  row. Code that expects a transfer should check `activityType`.
- Activity updates sent through the addon bridge are projected onto the public
  SDK fields (including the legacy `notes` alias). Native-only controls such as
  `unlinkTransferPairId` are not forwarded by `update` or `saveMany`;
  `activities.unlinkTransfer` retains its separate function grant.

### Fixed

- The package root exports the data types' runtime values, not only their types:
  `ActivityType`, `ACTIVITY_TYPES`, `ActivityStatus`, `ACTIVITY_SUBTYPES`,
  `AssetKind`, `QuoteMode`, `DataSource`, `AccountType`, `HoldingType`,
  `ACTIVITY_TYPE_PREFIX_LENGTH`, `getEffectiveType` and `hasUserOverride`.
  Before, they were exported as types only, so code such as
  `ACTIVITY_SUBTYPES.CONVERSION_OUT` failed to compile (TS1362, "cannot be used
  as a value because it was exported using 'export type'"). The host supplies
  the SDK at run time, so add-ons that use these values must set
  `minWealthfolioVersion` to `3.12.0` or newer.

## [3.11.0] - 2026-10-22

### Added

- Theme tokens for components: `Button`, `Input`, `Textarea`, `Select`,
  `Toggle`, `Switch`, `Card`, `CardTitle`, `Badge`, `Dialog`, `AlertDialog`,
  `Sheet`, the popups (select, menu, popover, hover card, command, combobox) and
  `AnimatedToggleGroup` read their corners, field height, surfaces, borders and
  shadows from CSS variables (`--button-*`, `--control-*`, `--field-*`,
  `--switch-*`, `--card-*`, `--popup-*`, `--overlay-*`, `--dialog-radius`,
  `--sheet-bg`, `--badge-radius`, `--segmented-*`). The host's Classic theme
  sets them to the previous look. Classes an addon passes still win, in dark
  mode too: an outline `Button`'s own background or border is no longer replaced
  by the variant's dark colours. `Button` also sets `data-variant` and
  `data-size`, as shadcn's does.
- `AnimatedToggleGroup` items take an optional `aria-label`, for options whose
  visible label needs more context.
- `Button` variant `field`, for a button that opens a picker in a form: it takes
  `SelectTrigger`'s surface, border, radius, label weight and hover, so a picker
  matches the selects beside it.
- `cardSurfaceClassName`, exported with `Card`: the card's surface, border,
  radius and shadow as classes, for an element that must stay something else (a
  link, say) but look like a card.
- `IncomeSummary.unconvertedCurrencies`, the currencies whose income has no
  exchange rate to the summary's currency. Requires a Wealthfolio release that
  ships it (unreleased at the time of writing).
- Status surface colours for callouts, banners and pills: `--success-subtle`,
  `--warning-subtle`, `--destructive-subtle` and `--info-subtle`, each with
  `-foreground` (text) and `-border`. Text on a tint of a status colour
  (`--warning` at 10%) does not reach 4.5:1 contrast; these pairs do, in light
  and dark. `Alert`'s `destructive`, `warning` and `success` variants show them
  as a translucent surface with a hairline border; `error` is now the same as
  `destructive`. `statusSurfaceVariants({ status })` gives that surface (fill,
  hairline and top highlight, no text colour) for panels and cards that carry a
  status but hold other content.
- `Badge` variants `success-subtle`, `warning-subtle`, `destructive-subtle` and
  `info-subtle`: pale pills on the status surfaces, for confidences, changes and
  states.
- `DirectionProvider` and `useDirection` from `@wealthfolio/ui`. The addon
  sandbox now sets `<html dir>` and provides the host's reading direction, so
  `@wealthfolio/ui` menus, selects, tabs and sliders follow it. Read it with
  `useDirection()` to mirror an addon's own layout.
- `SheetContent` takes `side="inline-start"` and `side="inline-end"`, which
  follow the reading direction; `inline-end` is the new default. `left` and
  `right` stay physical, as in shadcn.
- `stripBidiControls(text)` from `@wealthfolio/ui` removes the invisible bidi
  marks formatted values carry in right-to-left pages, for code that measures or
  cuts them.

### Changed

- **Breaking:** `@wealthfolio/ui` components move from Radix to
  [Base UI](https://base-ui.com) and follow its API.
  - `asChild` is replaced by `render` on `Button`, `Badge`, `Item`,
    `DropdownMenuItem` and every trigger and close part:
    `<Badge render={<a href="…" />}>Docs</Badge>`. A link that looks like a
    button is the link itself with `buttonVariants()`, not a `Button`, which
    gives what it renders button semantics. `Button` renders `type="button"`;
    submit buttons need `type="submit"`.
  - State attributes are Base UI's instead of Radix's `data-state`:
    `data-checked`/`data-unchecked` (`Switch`, `Checkbox`, `RadioGroupItem`),
    `data-active` (`TabsTrigger`), `aria-pressed` (`Toggle`, `ToggleGroupItem`),
    `data-panel-open` (collapsible and accordion triggers), `data-popup-open`
    (popover, menu and select triggers), `data-open`/`data-closed` (panels,
    popups and overlays, with `--collapsible-panel-height` and
    `--accordion-panel-height`), and `data-disabled`. Popups use
    `--anchor-width`, `--available-height` and `--transform-origin` instead of
    the Radix variables, and keep 5px from the viewport edge.
  - `Checkbox` takes `indeterminate` instead of `checked="indeterminate"`;
    `ToggleGroup` takes `multiple` and array values instead of `type` and a
    string (the old form still works, deprecated), and `Accordion` likewise (no
    `collapsible`; single items always close); `AvatarFallback` takes `delay`
    instead of `delayMs`; `Tabs`, `RadioGroup` and `ToggleGroup` change
    callbacks receive `(value, eventDetails)`. Tabs still activate as arrow keys
    move focus; for manual activation, `<Tabs activationMode="manual">` becomes
    `<TabsList activateOnFocus={false}>`.
  - Single-select `ToggleGroup` items are toggle buttons (`aria-pressed`)
    instead of radios, and `Separator` is announced as a separator.
  - Tooltip and hover card delays are set on the trigger (`delay`, `closeDelay`)
    or, for tooltips, on `TooltipProvider` (`delay` instead of `delayDuration`);
    `HoverCard` no longer takes `openDelay`/`closeDelay`. Their content takes
    `side`, `align`, `sideOffset` and `alignOffset` (`TooltipContent` also
    `collisionPadding`), renders in a portal, and uses `--transform-origin`.
    `TooltipPortal` is removed.
  - Tooltips are visual labels: the content no longer has `role="tooltip"` and
    is not announced as the trigger's description, so give the trigger an
    accessible name.
  - Content focus and dismiss callbacks move: `onOpenAutoFocus` and
    `onCloseAutoFocus` become `initialFocus` and `finalFocus` on the content;
    `onEscapeKeyDown` and `onInteractOutside` become checks of
    `eventDetails.reason` in the root's `onOpenChange(open, eventDetails)`,
    calling `eventDetails.cancel()` to stay open, and `Dialog` and `Sheet` take
    `disablePointerDismissal`. `PopoverAnchor` is replaced by `anchor` on
    `PopoverContent`.
  - `DropdownMenuItem` takes `onClick` instead of `onSelect`, and
    `closeOnClick={false}` instead of `event.preventDefault()` to stay open
    (`onSelect` still works, deprecated). `DropdownMenuLabel` and `SelectLabel`
    must sit inside a group.
  - `Select` shows the selected item's label only when given `items` (an array
    of `{ value, label }` or a value-to-label record); `onValueChange` can
    receive `null`; `SelectContent` takes `alignItemWithTrigger` instead of
    `position`.
  - `ScrollArea` wraps its children in Base UI's scroll content; `ScrollBar`
    takes Base UI's scrollbar props and shows while the area is hovered or
    scrolled.
  - `AlertDialogAction` still closes the dialog; call
    `event.preventBaseUIHandler()` in `onClick` to keep it open. `ActionConfirm`
    and `DeleteConfirm` take a single element as `button`.
- `Alert` lays out as a grid: an icon placed first sits in a tinted circle,
  centred on the title and description at any padding or font size (set a
  compact alert's size on `Alert`, e.g. `text-xs`). With an `AlertTitle`, the
  title takes the status colour and `AlertDescription` the page's text colour;
  without one, the sentence keeps the status colour. `AlertAction` is a column
  after the text, so a text button never covers it. `AlertTitle` renders a `div`
  instead of an `h5`. The icon is no longer absolutely positioned, so
  `[&>svg]:absolute`-style overrides are not needed.
- `@wealthfolio/ui` controls show keyboard focus as a 2px outline in the
  `--ring` colour instead of a box-shadow ring, so it stays visible in
  forced-colors mode. To hide it on a control placed inside another focus
  indicator, pass `focus-visible:outline-none`; `focus-visible:ring-0` no longer
  hides it. `SelectTrigger` and the dialog and sheet close buttons show it on
  keyboard focus only (`:focus-visible`), not after a click.
- `Button`'s `destructive` variant is a pale red button (red text on
  `--destructive-subtle`, a deeper tint on hover) instead of solid red with
  white text. `AlertDialogAction` takes `variant`, so a dialog's destructive
  confirm is `<AlertDialogAction variant="destructive">` rather than
  `bg-destructive` overrides.
- Dialog, AlertDialog and Sheet backdrops are shadcn's light overlay: 10% black
  with a light blur instead of 50–80% black. `AlertDialogAction` and
  `AlertDialogCancel` take `size` as well as `variant`; `AlertDialogAction`
  still closes the dialog (shadcn's does not).
- `SelectContent` opens its list over the field (`alignItemWithTrigger` defaults
  to `true`, as in shadcn), with the selected tick on the right so the texts
  line up; pass `alignItemWithTrigger={false}` to open below it.
  `DropdownMenuItem variant="destructive"` highlights on the pale red status
  surface. `PopoverHeader`, `PopoverTitle` and `PopoverDescription` are added.
- `TooltipContent` is shadcn's dark bubble: `--foreground` fill, `--background`
  text, 12 px text, an arrow and a 20rem maximum width. Muted text inside a
  tooltip needs `text-background/70` rather than `text-muted-foreground`, which
  is unreadable on the dark fill. The arrow takes the bubble's colour, so a
  `bg-destructive` override keeps a matching arrow. The bubble's last child is
  now the arrow: use `flex flex-col gap-*` instead of `space-y-*` on
  `TooltipContent`, or the last line gains a bottom margin.
- `CommandDialog` takes `title` and `description`, rendered for screen readers
  only (defaults "Command Palette" and "Search for a command to run..."), and
  `showCloseButton` (default `true`). Pass your own title through `title` rather
  than rendering a `DialogTitle` inside it. Icons in a `CommandItem` keep a
  `size-*` class they set; others are still 16 px.
- Controls follow shadcn's Base UI sources on Wealthfolio's look. `Button` has a
  transparent 1 px border (outline and filled buttons share one box, so buttons
  are 2 px wider), nudges down 1 px while pressed, and keeps its hover fill
  while the menu, select or popover it opens is open (`aria-haspopup` and
  `aria-expanded`); a collapsible or accordion trigger stays unfilled.
  `Checkbox`, `RadioGroupItem` and `Switch` have a larger invisible hit area,
  and a label with `peer-data-disabled:` now dims next to a disabled radio.
  `Input` is Base UI's `Input`, so it works inside a Base UI `Field`. `Textarea`
  is a function component with `data-slot="textarea"`. `Switch` exposes `size`
  as a `data-size` attribute. `ToggleGroup` takes `spacing` (gap in spacing
  steps, default 1; 0 joins the items) and `orientation`. `TabsList` takes
  `variant="line"` (an underline instead of the pill), tabs support
  `orientation="vertical"`, and `tabsListVariants` is exported. Fields, select
  triggers, toggles and switches show `aria-invalid`.
- The remaining primitives carry shadcn's data-slots and parts. Added:
  `CardAction` (a header holding it becomes two columns with the action on the
  right), `AvatarBadge`, `AvatarGroup`, `AvatarGroupCount`, `Badge` variants
  `ghost` and `link`, and `Item` size `xs`. A `TableRow` keeps its hover fill
  while a menu or popover inside it is open. `Card`, `Table`, `Skeleton` and the
  `InputOTP` parts are function components (refs still pass through).
  `data-horizontal:` and `data-vertical:` variants match `data-orientation`, as
  in shadcn. A size set by a variant class overrides a call site's plain size
  class, so components keep sizes callers may override as plain classes.
- `DropdownMenuContent` and `DropdownMenuSubContent` take shadcn's rounded menu
  look: 16 px corners, a hairline ring and a large soft shadow instead of a
  border. Items, checkbox and radio items and sub-triggers have 12 px corners
  and roomier padding (`px-3 py-2`); `inset` indents to `pl-9.5`. Check and
  radio indicators stay on the left.
- `SelectContent`, `PopoverContent`, `HoverCardContent` and `Command` take the
  same rounded look as menus: 16 px corners, a hairline ring and a soft shadow
  instead of a border. Select and command rows have 12 px corners and `py-2`
  (command rows `px-3`); select rows keep `pl-2` so their text lines up with the
  field when the list opens over it.
- `PopoverContent` is at most as tall as the space beside its trigger
  (`--available-height`) and scrolls beyond it, as menus and select lists do, so
  a tall popover no longer runs off the screen.
- `DataTable` and `DataGrid` are drawn on a `Card` (its surface, border, radius
  and shadow). Their sticky header, footer and pinned cells paint the card
  surface, and the table's header row loses its muted tint. Pass `card={false}`
  to `DataTable` for a table already inside a card or dialog to keep the
  previous bordered frame.
- `Spinner`, shadcn's spinner on the Loader2 icon. It is decorative
  (`aria-hidden`) unless you pass a translated `aria-label`, which makes it a
  `status`. `ProgressIndicator` uses it and is now built on `DialogContent` (no
  close button), with a primary progress bar instead of a red-to-yellow
  gradient.
- `EmptyPlaceholder` is deprecated in favour of shadcn's `Empty` (it still
  renders, as a wrapper over `Empty`): `Empty` > `EmptyHeader` >
  `EmptyMedia variant="icon"` (the muted icon circle), `EmptyTitle`,
  `EmptyDescription`, then `EmptyContent` for actions.
  `<EmptyPlaceholder.Icon name="Wallet" />` becomes
  `<EmptyMedia variant="icon"><Icons.Wallet /></EmptyMedia>`.
- `Combobox` and its parts (`ComboboxInput`, `ComboboxContent`, `ComboboxList`,
  `ComboboxItem`, `ComboboxChips` and the rest) from shadcn, on Base UI's
  combobox. `SearchableSelect` keeps its props and is built on it: typing
  filters on the option labels, and arrow keys and Enter pick an option.
- **Breaking:** `Autocomplete` is removed; use `Combobox`.
- In dark mode `--success-subtle-foreground` is green-200, the step the other
  status text colours use, so success text reads green rather than near-white.
- `IncomeSummary` totals and breakdowns leave out income that has no exchange
  rate to the summary's currency, instead of counting it as if it were already
  in that currency. `byCurrency` still includes it.
- `IncomeSummary.yoyGrowth` is `null` for `YTD` and `LAST_YEAR` when the year
  before has no income to compare with, instead of `0`.
- `DateRangeSelector` and `IntervalSelector` carry `data-no-swipe-drag`, so on a
  page that switches views with a horizontal swipe, a sideways drag on them
  scrolls their presets instead. On phones `DateRangeSelector` uses the
  `compact` size, as `IntervalSelector` does.

### Deprecated

These keep addons built against earlier SDKs working on the Base UI components.
The app does not use them; they are removed in the next major SDK version.

- `EmptyPlaceholder` (props and compound forms), rendered with `Empty`. Without
  it, an addon that imports it fails to load.
- `DropdownMenuItem` `onSelect`: called on click; calling `preventDefault()` on
  its event keeps the menu open, as with Radix.
- `ToggleGroup` `type`: `type="single"` takes and returns a string (`""` when
  nothing is pressed) and `type="multiple"` maps to `multiple`.

## [3.9.0] - 2026-09-27

### Added

- `NetworkRequest.timeoutSecs` for longer-running addon HTTP requests. Defaults
  to 10 seconds; positive integer values are capped server-side at 120 seconds.
- `SpendingAPI.getReport()` and `SpendingAPI.searchCashActivities()` for
  read-only aggregate reports and categorized transaction searches. Transaction
  search requires the high-risk `activities.searchCashActivities` permission.
  Reports include `baseCurrency` to identify the currency of all monetary
  amounts.

## [3.8.0] - 2026-09-07

### Added

- Optional `ActivityImport.isExternal` boundary override for transfer and credit
  imports.
- `ExchangeRatesAPI.getRatesForDates(pairs)` for batched date-specific FX-rate
  lookups, with per-pair errors and Wealthfolio's standard FX resolution rules.
- `ctx.api.spending` (`SpendingAPI`) — `isEnabled()`, `getCategories()`,
  `getRules()`, `saveRule()`, `deleteRule()`, `rerunRules()`, letting addons
  classify activities into the user's existing spend-category taxonomy via
  Wealthfolio's categorization-rules engine. Requires a Wealthfolio release that
  ships this bridge (unreleased at the time of writing). See the
  [Spend Categorization API reference](../../docs/addons/addon-api-reference.md#spend-categorization-api).
- `registerTranslations()` and `useAddonTranslation()` for translating addon UI
  strings. Resources live on a dedicated i18next instance inside the addon
  sandbox, isolated from the host catalog; the language follows the host
  setting. Requires a Wealthfolio release that ships this sandbox runtime
  (unreleased at the time of writing). See the
  [Addon Localization guide](../../docs/addons/addon-localization.md).
- Optional `status` and `needsReview` fields on `ActivityCreate` and
  `ActivityUpdate`.

### Changed

- `ActivityUpdate.asset` now has explicit patch semantics: omit it to preserve
  the current asset, or pass an empty object to clear the asset association.
- Host-provided `@wealthfolio/addon-sdk` and `@wealthfolio/ui` dependency ranges
  are now `^3.8.0`.

## [3.7.0] - 2026-08-10

Wealthfolio 3.7 adds private packaged assets while preserving the documented
v3.6 addon runtime contract. See the
[v3.6 → v3.7 migration guide](../../docs/addons/addon-migration-guide-v3.6-to-v3.7.md).

### Added

- `AddonContext.assets` (`AddonAssets`) with `list()`, `has()`, `getBlob()`, and
  lifecycle-scoped `getUrl()` methods.
- `AddonAsset` metadata and `ExtractedAddon.assets` for host/runtime package
  integration.
- Automatic indexing of `assets/**` and `dist/assets/**`, including local CSS
  `url(...)` rewriting for sandbox-safe Blob URLs.

### Changed

- Addon enable functions and returned disable callbacks may be asynchronous.
- Development loading uses coherent, generation-addressed runtime package
  snapshots. Wealthfolio 3.7 requires `@wealthfolio/addon-dev-tools` 3.7 or
  newer for live development.

### Compatibility

- Existing v3.6 bundles remain supported. Addons that use `ctx.assets` must set
  `minWealthfolioVersion` to `3.7.0` or newer.

## [3.6.1] - 2026-07-06

Follow-up to the v3.6 sandbox release: sidebar icons are now a typed, curated
set. See the
[v3.5 → v3.6 migration guide](../../docs/addons/addon-migration-guide-v3.5-to-v3.6.md).

### Breaking

- **`SidebarItemConfig.icon`** is now a typed `AddonIconName` (was `string`).
  Names outside the curated set fail type-checking; unknown or omitted names
  render a neutral `caret-right` fallback at runtime.

### Added

- `AddonIconName` type and `ADDON_ICON_NAMES` — the curated set of duotone
  Phosphor sidebar icon names, exported from the package entry point.

## [3.6.0] - 2026-07-04

Addons now run in an isolated sandbox iframe. This is a **breaking** release for
addons that register routes. See the
[v3.5 → v3.6 migration guide](../../docs/addons/addon-migration-guide-v3.5-to-v3.6.md).

### Breaking

- **Route registration**: `RouteConfig.component` (a lazy React component) is
  replaced by `RouteConfig.render(ctx)`, which mounts into a host-provided
  `ctx.root: HTMLElement`. New types: `AddonRouteRenderer`,
  `AddonRouteRenderContext`, `AddonRouteLocation`.
- **React exports removed**: the SDK no longer re-exports `React` / `ReactDOM`
  from host globals. Import from `react` / `react-dom/client`; mark them
  `external` in your build.
- **`SidebarItemConfig`**: `icon` is now a host-supported icon name (`string`)
  instead of a `React.ReactNode`, and the `onClick` handler was removed — use
  `route`.
- **React** guaranteed version bumped 19.1.1 → 19.2.4.

### Added

- `HOST_DEPENDENCIES` export — the versioned packages the sandbox provides
  (react, react-dom, @tanstack/react-query, @wealthfolio/ui, date-fns,
  lucide-react, recharts).
- Brokered networking: `ctx.api.network.request()` with manifest-declared
  `network.allowedHosts` and bearer auth resolved from scoped secret storage
  (`NetworkAPI`, `NetworkRequest`, `NetworkResponse`, `NetworkAuth`).
- Manifest fields: `minWealthfolioVersion`, `hostDependencies`, `network`,
  `sha256`. `AddonHostDependencies` type.
- Addon SDK tax fields on activity/data types (#1188).

## [3.5.1] - 2026-06-09

Also includes the unpublished 3.4.0 and 3.5.0.

### Added

- `PerformanceResult` — a comprehensive performance model replacing
  `PerformanceMetrics`, with supporting types `PerformanceScopeDescriptor`,
  `PerformancePeriod`, `ReturnMethod`, `PerformanceReturns`,
  `PerformanceAttribution`, `PerformanceRisk`, `PerformanceDataQuality`.
- Goal enrichment: `GoalType`, `GoalLifecycle`, `GoalHealth` types; `Goal` gains
  `goalType`, `statusHealth`, `priority`, `coverImageKey`, `currency`, dates,
  valuation summaries, and timestamps. `GoalProgress` gains `goalId`,
  `statusHealth`, `targetDate`.
- Asset resolution: `AssetResolutionInput` (`quoteCcy`, `instrumentType`,
  `providerId`, `providerSymbol`); an `asset` field on `ActivityCreate` /
  `ActivityUpdate`; `assetId` on `ActivityImport`.
- Provider-aware market data: `providerId` / `providerSymbol` plus canonical
  `canonicalSymbol` / `canonicalExchangeMic` on `SymbolSearchResult`;
  `DividendEvent` type and `FetchDividendsOptions`.
- `AccountType` gains `CREDIT_CARD`; `Settings.defaultReturnMetric`
  (`'twr' | 'irr' | 'valueReturn'`).
- Base-currency fields on `AccountValuation` (`totalValueBase`, `costBasisBase`,
  `netContributionBase`, …) and provider/quote fields on `SnapshotHoldingInput`
  / `SnapshotPositionInput`.

### Changed

- Performance API now returns the new `Result` types: `calculateHistory()` (with
  `startDate` / `endDate` now optional) and `calculateSummary()` return
  `PerformanceResult`; `calculateAccountsSimple()`, `AccountSummaryView`, and
  `AccountGroup` use `SimplePerformanceResult`.
- `fetchDividends()` accepts an optional `FetchDividendsOptions` and returns
  `DividendEvent[]` (was `YahooDividend[]`).
- `backupDatabase()` returns `{ filename: string }` (dropped the
  `data: Uint8Array` payload).

### Deprecated

- `PerformanceMetrics` / `SimplePerformanceMetrics` (aliases for their `Result`
  counterparts), `SymbolInput` (use `AssetResolutionInput`), and the `symbol`
  field on `ActivityCreate` / `ActivityUpdate` (use `asset`).

### Removed

- `YahooDividend` (replaced by `DividendEvent`); `dayGainLossAmount` and
  `dayReturnPercentModDietz` from `SimplePerformanceResult`.

## [3.3.0] - 2026-05-01

### Added

- `GoalsAPI.getFunding(goalId)` and `saveFunding(goalId, rules)`, with matching
  `getFunding` / `saveFunding` functions under the renamed `financial-planning`
  permission.
- `GoalAllocation.taxBucket`.

### Changed

- `Goal.isAchieved` replaced by `Goal.statusLifecycle`
  (`'active' | 'achieved' | 'archived'`).
- `GoalAllocation.percentAllocation` renamed to `sharePercent`.
- `goals` permission category renamed to `financial-planning`.

### Deprecated

- `GoalsAPI.updateAllocations()` (use `saveFunding`) and `getAllocations()` (use
  `getAll()` + `getFunding(goalId)`).

## [3.2.0] - 2026-04-02

### Changed

- `ActivitiesAPI.checkImport()` dropped its `accountId` parameter — now
  `checkImport(activities)`, a read-only preview.
- `ActivitiesAPI.getImportMapping()` accepts an optional `contextKind` (default
  `'ACTIVITY'`).
- `ImportMappingData.fieldMappings` widened to
  `Record<string, string | string[]>`.
- `PerformanceMetrics.periodReturn` is now nullable (`number | null`).

## [3.1.1] - 2026-03-14

A large release that overhauls the asset and activity data models (also includes
the unpublished 3.0.1–3.1.0). **Breaking** for addons that read or write assets,
activities, or quotes.

### Breaking

- **Asset model** is now keyed by an opaque UUID instead of a symbol. `Asset` is
  redesigned with `kind` (`AssetKind`), `displayCode`, `quoteMode`, `quoteCcy`,
  `instrumentType`, `instrumentSymbol`, `instrumentKey`, `providerConfig`, …;
  removed `symbol`, `isin`, `assetClass`, `countries`, `sectors`, `dataSource`,
  and more.
- **Activity model** redesigned: `type` → `activityType`, `date` →
  `activityDate`, `assetId` now optional, monetary/quantity fields are decimal
  strings; new lifecycle fields (`subtype`, `status`, `settlementDate`,
  `idempotencyKey`, `importRunId`, `metadata`, …). `ActivityType` is now a
  closed set of 14 (removed `ADD_HOLDING` / `REMOVE_HOLDING`; added `SPLIT`,
  `CREDIT`, `ADJUSTMENT`, `UNKNOWN`).
- **Quotes / assets APIs** now take `assetId` instead of `symbol`:
  `QuotesAPI.update()` / `getHistory()`, `Quote` / `QuoteUpdate`,
  `MarketDataAPI.sync(assetIds)`. `AssetsAPI.updateDataSource()` →
  `updateQuoteMode(assetId, quoteMode)`. `searchTicker()` returns
  `SymbolSearchResult` (renamed from `QuoteSummary`).
- `ActivitiesAPI.import()` returns `ImportActivitiesResult` (was
  `ActivityImport[]`); `SettingsAPI.update()` takes `Partial<Settings>`;
  `IncomeSummary.bySymbol` → `byAsset`.

### Added

- New APIs: `SnapshotsAPI` (holdings snapshots) and `ToastAPI` (`success` /
  `error` / `warning` / `info`), each with a matching permission category;
  `MarketDataAPI.fetchDividends(symbol)`.
- Activity taxonomy: `ActivityStatus`, `ACTIVITY_SUBTYPES` / `ActivitySubtype`,
  `AssetKind`, `QuoteMode` constants; helpers `getEffectiveType()` and
  `hasUserOverride()`.
- `calculateGoalProgress()` helper (new `goal-progress` module).
- Import/sync types (`ImportRun*`, `BrokerSyncState`, `SyncStatus`), snapshot
  types (`Snapshot*`), classification types (`AssetClassifications`,
  `TaxonomyCategory`, `CategoryWithWeight`), and `QueryKeys.SNAPSHOTS`.
- React peer dependency bumped to `^19.2.4`.

### Removed

- `AssetProfile`, `MarketData`, `Sector`, `Country`, `SettingsContextType`;
  `ActivityType` values `ADD_HOLDING` / `REMOVE_HOLDING`.

## [3.0.0] - 2026-02-24

### Breaking

- React peer dependency updated to 19 (`ReactVersion` `18.3.1` → `19.1.1`).
- `ActivitiesAPI.search()` now takes typed `ActivitySearchFilters` and
  `ActivitySort` (was `unknown`).
- `ActivitiesAPI.saveMany()` takes `ActivityBulkMutationRequest` and returns
  `ActivityBulkMutationResult` (was `ActivityUpdate[]` → `Activity[]`).

### Added

- Bulk-mutation types: `ActivityBulkMutationRequest`,
  `ActivityBulkMutationResult`, `ActivityBulkMutationError`,
  `ActivityBulkIdentifierMapping`; exported `ActivitySearchFilters` and
  `ActivitySort`.
- `Activity.assetDataSource`, `ActivityCreate.id` / `assetDataSource`,
  `UpdateAssetProfile.symbolMapping`.

### Changed

- Build now emits `.js` / `.d.ts` (was `.mjs` / `.d.mts`); the types entry moved
  to `dist/src/index.d.ts`.

## [2.0.0] - 2025-11-22

### Breaking

- Package now ships as an ES module (`"type": "module"`).

### Changed

- Tightened types: loose `any` parameters/returns replaced with `unknown` across
  `AccountsAPI.create()`, `ActivitiesAPI.search()`, `GoalsAPI.create()`,
  `FilesAPI.openSaveDialog()`, `QueryAPI.getClient()`, `isAddonManifest()`, and
  `RouteConfig.component`.
- `DateRange` and `TrackedItem` changed from type aliases to interfaces.

## [1.0.0] - 2024-12-19

### Added

- **Initial Release** - Complete TypeScript SDK for building Wealthfolio addons
- **Core Types**: AddonContext, SidebarManager, RouterManager, and event
  handling
- **Data Types**: Comprehensive financial data models (Account, Activity, Asset,
  Holding, etc.)
- **Permission System**: Risk-based permission categorization with validation
  and security controls
- **Manifest Management**: Validation, compatibility checks, and metadata
  handling
- **Host API Interface**: Secure communication layer between addons and
  Wealthfolio
- **Utility Functions**: Addon validation, version compatibility, ID generation,
  and size formatting
- **Development Tools**: Complete TypeScript definitions and development
  utilities

### Features

- Enhanced type safety with complete data type definitions
- Permission system with risk-based categorization (low, medium, high)
- Addon lifecycle management (install, validate, update, enable/disable)
- Development and runtime manifest types
- Comprehensive export definitions for all addon functionality
- Support for addon store listings and metadata

### Technical

- ESM module format with TypeScript declarations
- React peer dependency support (^18.0.0)
- Node.js 20+ compatibility
- MIT licensed for maximum compatibility
- Complete build pipeline with tsup
- Comprehensive type exports and module structure
