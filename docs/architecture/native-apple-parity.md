# Native Apple app: parity list

The native app replaces the Tauri app on iPhone, iPad and Mac through an
ordinary update, so anything missing here is something people lose. This list
holds everything they can do today. The design is in
[Native Apple app](native-apple-app.md).

Compared on 14 December 2026: the current app at `main` (`7d5a4d216`) against
the native app at `f1290aa67`. It comes from reading the code, not from using
the apps side by side.

The three dashboard pages were then compared on 14 December 2026 with both apps
running on the same demo data, on an iPhone and an iPad simulator and on the
Mac. Their lines say what was not seen there.

## How to use this list

- A ticked box works in the native app. "Partly" says what is missing and stays
  unticked.
- The current app offers an item on every device unless the line says otherwise.
  **Wide** means iPad and Mac, where the current app uses its desktop layout.
  The editable grids need a window at least 1,024 points wide.
- The native app must offer each item on at least the same devices. The layout
  can differ, and it should use Apple's own controls.
- A pull request that builds an item ticks it. A pull request that adds a
  feature to the web app adds a line here.
- The switch happens when every box is ticked, or when its line records the
  decision to leave it out.

## Fix first

These could change saved data, so they came before any new screen. All are fixed
on this branch and covered by tests in `crates/native-bridge`.

- [x] Editing an activity keeps its time of day, also when the day changes
- [x] Clearing a fee saves as no fee
- [x] Editing a trade shows its total. One the user or a broker set stays until
      they choose the calculated one

The form still doesn't show the subtype, tax, exchange rate or option contract.
An edit keeps their stored values.

## Shell and navigation

**Getting around**

- [x] Sidebar on iPad and Mac, with expand and collapse
- [x] Search button and profile menu in the sidebar
- [x] iPhone tabs, each with its own page stack
- [x] Swipe between dashboard pages, and pick one from the header
- [x] Add-on pages in the sidebar and in More
- [ ] Goals, Assistant and Connect in the sidebar and in More (placeholders)
- [ ] Income, Spending and Overview tabs in Insights (placeholders). Spending
      shows only when it is turned on
- [ ] Search in the iPhone tab bar
- [ ] Pin and unpin add-ons. A single add-on pins itself, and on iPhone the
      first pin takes the Holdings tab. Partly: in the sidebar, not yet checked
      with a real add-on; nothing on iPhone
- [ ] Floating navigation bar instead of the sidebar (wide)
- [ ] Focus mode, which hides all navigation (wide)
- [x] Reopen on the last dashboard page
- [ ] Links that open a given tab, and older paths that add-ons may still use
- [ ] Warning before leaving unsaved edits
- [ ] Several windows on iPad (declared in the Tauri app; check how it behaves)

**Launcher (⌘K, ⌘P, or Search on iPhone)**

On iPad and Mac; not on iPhone yet.

- [ ] Go to any page, add-on pages included. Partly: iPad and Mac only
- [ ] Search holdings and accounts, and open one. Partly: iPad and Mac only
- [ ] Recent items. Partly: iPad and Mac only
- [ ] Add a transaction, holding, expense or income. Typing finds buy, sell,
      dividend, deposit, withdrawal and interest. Partly: a transaction only,
      and those words open the form without picking the type
- [ ] Fill in the account or asset of the page it was opened from, then return
- [ ] Update prices, rebuild history, show or hide balances, change light or
      dark mode, switch navigation, focus mode. Partly: no navigation switch or
      focus mode

**Mac menus**

- [ ] Settings (⌘,)
- [ ] New Activity (⌘N), Import (⌘⇧I), Export Data
- [ ] Go to each section (⌘1 to ⌘7)
- [ ] Report an issue, check for updates, about
- [ ] Remember the window's size and position (the system may do this; check)

**Progress, messages and links**

- [x] Hide or show amounts
- [x] Startup error with Retry
- [x] Refresh when the app opens and when it comes back
- [ ] Pull to refresh. Partly: it doesn't sync devices
- [ ] Progress on every page. Partly: only on the Investments dashboard
- [ ] Update when the day changes while the app is open
- [ ] Messages for failed or skipped prices, a failed update and an invalid
      snapshot date, with a way to Data health
- [ ] Messages for a broker sync starting, finishing with its counts, or failing
- [ ] Prompt to review new accounts
- [ ] Connect status in the navigation, with a mark when sync needs attention
- [ ] `wealthfolio://` links and Connect web links
- [ ] Health badge beside the headline amount
- [ ] Log files

**Updates (Mac)**

- [ ] New version with notes, screenshots and the changelog
- [ ] Install with progress and retry, then restart
- [ ] Remind me later (3 days), and automatic checks on or off

## Onboarding

- [x] Base currency and timezone
- [ ] Explanation of the two tracking modes
- [ ] Language, region and formats with a preview
- [ ] Currency suggested from the region. Partly: from the device only
- [ ] Light or dark mode, theme and font
- [ ] Text size (Mac)
- [ ] Gain and loss colors, asked only where red can mean gain
- [ ] Wealthfolio Connect step (Mac)
- [ ] Finish on adding accounts

## Dashboard

**Investments**

- [x] Total value, and a chart that can be scrubbed
- [x] Preset periods
- [x] Accounts with value and return, in groups that expand
- [x] Empty state that leads to adding an account
- [ ] Period gain and return, with how it is worked out and a choice of method.
      Built. Not seen, because the demo data has no such case: the name of a
      fallback method, and the gain hidden when history is incomplete
- [x] One period shared by the dashboard pages, and remembered
- [x] A specific month, year or date range, and previous or next period
- [x] Net deposits on the chart
- [ ] Show one saved portfolio, and remember it. Partly: no search in the menu.
      Falling back when it is deleted is built but not seen
- [ ] Actions. Partly: add transaction, update prices and refresh full history
      work. Syncing brokers and devices needs Connect, and Data health needs its
      page
- [x] Grouped or flat accounts, remembered
- [x] The reason a return is missing
- [ ] A failure in one part doesn't fail the whole dashboard. Built and unit
      tested, not seen in the app
- [ ] Top holdings. Built on every device. Not seen: option details and the
      incomplete-holdings notice
- [ ] Up to five goals with progress. Partly: "View all", creating the first one
      and opening one need the Goals screen
- [ ] "As of" time and data notices. Partly: the time is in the actions menu.
      The notices need Data health

**Net Worth**

- [x] Net worth, and assets and liabilities by category
- [ ] Change over the period, with "New" or a multiple for very large changes.
      Built. The multiple was not seen
- [x] Assets and liabilities in the chart reading
- [x] Specific month, year or date range, and stepping
- [ ] Each row's share and change, sections that collapse, and the total. The
      "known subtotal" for incomplete data is built but not seen
- [x] Composition bar
- [x] Flow diagram, shown or hidden, with detail for each part
- [x] Investments by class, then sub-category, then holding
- [ ] Category detail: value, change, trend and items. Partly: items don't open,
      because property and liability pages don't exist
- [x] Monthly pace against the 12-month average, with what drove it
- [x] Momentum against the prior period
- [ ] Needs attention: missing rate or valuation, values older than 90 days,
      mortgages not linked to a property. Built, but not seen: the demo data
      needs none. Updating an old value needs the asset sheets
- [ ] Add an asset or liability, and manage them

**Spending** is under [Spending](#spending).

## Holdings

**Investments**

- [x] Search by name or symbol
- [x] Incomplete-accounts notice
- [ ] Show a portfolio, one account or several, remembered
- [ ] Filter by asset type. Partly: securities or cash only
- [ ] Open or closed positions
- [ ] Arrive from Data health already filtered, and clear it
- [ ] Sort by value or symbol. Rows show the day's change, gain or return,
      remembered
- [ ] Table with sortable columns that can be shown or hidden (wide): position,
      name, quantity, price, average price, cost, value, weight, total gain,
      total return, day's gain, unrealized, realized, income, type, currency
- [ ] Closed positions: cost, proceeds, realized gain and return, income
- [ ] Values in the asset's currency or the base currency (wide)
- [ ] Classify from the row (wide)
- [ ] Manual and Closed badges, and readable option names
- [ ] Cash: total and balance per account
- [ ] Add an asset, liability or activity, and update prices
- [ ] Empty state with add, update holdings and import

**Entering holdings by hand** (accounts tracked by holdings)

- [ ] Choose the date. Edit shares and average or total cost
- [ ] Add a holding by symbol, with a duplicate check. Remove one
- [ ] Cash per currency
- [ ] Delete the snapshot, and confirm before discarding changes

**Assets and liabilities**

- [ ] List personal assets with value and gain. Sort them, with the last
      valuation date (wide)
- [ ] Update value, value history, edit and delete from the row (wide)
- [ ] Liability totals: owed, paid down, monthly payments
- [ ] Loan cards: owed of original, debt-free date, and status (paid off,
      renewal due, update the balance)
- [ ] Update balance, schedule, edit and delete

## Asset page

- [x] Name and logo
- [x] Quantity, value, cost, weight, day's change, unrealized gain, total gain
      and total return
- [x] Price history chart over all dates
- [ ] Open the page for an asset that is closed, or that only has prices
- [ ] Change the logo, and copy the symbol
- [ ] Chart periods, with price and gain over the period
- [ ] Markers for trades, splits, income and transfers, the average cost line,
      and a day's activities when a marker is tapped
- [ ] Average cost, realized gain, income, currency effect, price return
- [ ] Open, close, high, low, adjusted close and volume
- [ ] Bond and option details
- [ ] Class, type, risk, industry and region. ISIN and notes
- [ ] Health banner with fetch again and clear

**Tabs**

- [ ] Lots by account: date, quantity, cost, value, gain, time held. Closed and
      partly sold lots, and quantities after splits
- [ ] The asset's activities: edit, delete, duplicate
- [ ] Snapshots that hold the asset: edit one, or remove the position from it
- [ ] Daily prices: add, edit, delete, and automatic or manual prices. Edit in a
      grid with multiple delete (wide)

**Actions**

- [ ] Buy, sell, dividend or other activity with the asset filled in
- [ ] Confirm that an option expired
- [ ] Update this asset's prices, refresh full history, reset provider history
- [ ] Edit name, ISIN, notes, currency, type, exchange, contract multiplier and
      bond terms
- [ ] Classify: one choice, or several with weights
- [ ] Automatic prices on or off, preferred provider, a symbol per provider, and
      the last fetch error
- [ ] The same page for exchange rates

## Securities list

- [ ] List with market, currency, latest price and its date
- [ ] Search. Filter by held or past, kind, price source, and up to date or
      stale
- [ ] Why a price is missing or behind
- [ ] Sort by column (wide)
- [ ] Add by search or by hand. Edit, classify, delete
- [ ] Update prices, and fetch history again
- [ ] Import prices from CSV: check, preview, overwrite, progress, format help

## Personal assets and loans

- [ ] Add a property, vehicle, collectible, precious metal, liability or other
- [ ] Metal type, quantity and unit
- [ ] Create a mortgage with a property, or link a liability to an asset
- [ ] Loan terms, with a live estimate. Estimate the balance from payments
- [ ] Asset page: value, gain, chart, details, linked loans and net equity
- [ ] Update a value. Value history: add, edit and delete, several at once
      (wide)
- [ ] Edit details, link or unlink a mortgage, delete

**Loans**

- [ ] Balance, next payment, progress through the term, renewal warning
- [ ] Balance chart: past, projected, renewal and payoff
- [ ] This term, payoff and details, with linked equity and loan-to-value
- [ ] Payments by year with totals and status. Events only
- [ ] Link or unlink withdrawals as payments, from the loan and from activity
      lists
- [ ] Suggestion when recent payments differ from the schedule
- [ ] Confirm the balance, record an extra repayment, change the rate, renew,
      recalculate, close
- [ ] Edit or delete an event
- [ ] Export the schedule

## Activities

**List**

- [x] Newest first, loading more on scroll
- [x] Search
- [x] Delete with confirmation
- [ ] Filter by date, account, portfolio (iPhone), type, instrument and status.
      Reset, and show that filters are on
- [ ] Remember filters, search, sorting and layout
- [ ] Sort by symbol, date or type (wide). Show or hide columns (wide)
- [ ] Compact or detailed rows (iPhone)
- [ ] Day headings, and running cash when one account is shown
- [ ] Full rows: subtype, option contract, payee, quantity × price, fee, tax
- [ ] Open the asset from a row
- [ ] Count shown of total, and retry when loading more fails
- [ ] Empty state with add, import, connect and clear filters
- [ ] Open already filtered from another page
- [ ] Sync brokers from the header
- [ ] Investments and Spending tabs when Spending is on
- [ ] Details: status, review reasons, option contract, charge lines, exchange
      rate, description, created and updated times
- [ ] Duplicate, including both sides of an exchange or conversion
- [ ] Warning that deleting a linked transfer removes both sides

**A day's activities** (opened from an account's chart)

- [ ] Starting, net and ending cash, with the balance after each row
- [ ] Where cash goes negative, with add a deposit or transfer

**Needs review**

- [ ] Banner with the count. Open only those rows
- [ ] Reasons on each row. Saving marks it reviewed. Partly: the trade form
      shows the flag and clears it
- [ ] Approve several at once (wide)

**Editable grid** (wide)

- [ ] Edit every field in place, symbols and new assets included
- [ ] Add, duplicate and delete rows. Save or discard everything together
- [ ] Link or unlink two selected transfers
- [ ] Copy, cut, paste, find, full keyboard use
- [ ] Resize, hide, sort and filter columns. Pages

**Form, all types**

- [x] Account, currency and notes
- [x] Search symbols in saved assets and market data
- [ ] Offer only accounts that allow the type
- [ ] Time of day
- [ ] Create a custom asset. Fill in the latest price
- [ ] Exchange rate with a conversion hint
- [ ] Bank or broker description
- [ ] Fees and taxes, each with named lines. Partly: one fee field
- [ ] Open with type, account and asset filled in, then return
- [ ] Warning for accounts that a broker syncs or that track holdings
- [ ] Change a cash activity to a transfer, deposit, withdrawal or credit
- [ ] Ask before discarding a half-filled form (iPhone)

**By type**

- [x] Deposit, withdrawal, fee and tax
- [ ] Buy and sell. Partly: stocks and funds at quantity × price
- [ ] Options: underlying, call or put, strike, expiration or a pasted symbol,
      contracts, premium, multiplier, open or close
- [ ] Bonds
- [ ] Sell short and buy to cover
- [ ] Calculated or custom total. Partly: an edit keeps or drops a custom total,
      but the form can't set a new one
- [ ] Available quantity and Sell all
- [ ] Warnings for selling or covering too much
- [ ] Dividend. Partly: no tax, no gross and received amounts, no reinvested or
      in-kind dividends, no return of capital (wide)
- [ ] Interest. Partly: no tax, symbol or staking rewards
- [ ] Credit: bonus, rebate, refund, reimbursement (new ones on wide only)
- [ ] Split
- [ ] Adjustment, option expiry included
- [ ] Transfer between accounts: cash, securities, credit card payments and
      different currencies
- [ ] Currency exchange inside one account
- [ ] Transfer from or to outside, with cost basis
- [ ] Fund conversion
- [ ] Add many starting positions at once

**Matching transfers**

- [ ] Suggested matches, compared side by side with their differences
- [ ] Search for a match by text, account, date, currency, asset and amount
- [ ] Link, unlink, or mark as external
- [ ] Turn a deposit or withdrawal into a transfer
- [ ] Match transfers page: certain pairs by route, link them all with progress
      and stop, and the groups that need a look

## Import

- [ ] CSV, Excel, OFX and QFX
- [ ] Drop a file on the page (wide)
- [ ] Separator, date format, decimals, header, rows to skip, detected
      automatically. Warning for ambiguous numbers
- [ ] Schwab, TD WebBroker, Trading 212 and Wealthsimple formats, with
      recognition of Wealthsimple and Schwab files
- [ ] Warnings for the wrong kind of export
- [ ] Remember the format per account. Save, update and delete formats
- [ ] Map columns, types, symbols and accounts
- [ ] Accounts in an OFX statement
- [ ] Match symbols, create or mark custom assets, retry, copy diagnostics
- [ ] Review rows: fix, skip, set account or currency in bulk, and flag
      duplicates with "import anyway"
- [ ] Filter the preview and the review (wide)
- [ ] Simpler flow for cash and credit card files
- [ ] Summary, result, import another
- [ ] Ask before leaving with work in progress
- [ ] Holdings files: map, edit, and see which snapshots are overwritten
- [ ] Help with sample files

## Accounts

**List and form**

- [x] List, create, edit, hide, archive and delete
- [x] Name, group, type, number, currency, tracking mode
- [ ] Search. Filter by active, hidden or archived. Partly: show archived only
- [ ] Institution, with a logo. Account logo
- [ ] Cost basis method: FIFO, average, LIFO, HIFO
- [ ] Count cash as cash or fixed income
- [ ] Explanations and checklist when changing the tracking mode. Credit cards
      stay on transactions
- [ ] Confirm archiving. Warn that broker sync brings a deleted account back
- [ ] Edit accounts synced from a broker. Partly: read-only

**Account page**

- [x] Value, gain, return, chart and periods
- [ ] Value in the account's own currency. Partly: base currency only
- [ ] How the return was calculated, and the risk detail
- [ ] Switch accounts from the title. Masked number with copy
- [ ] Cash balance by currency, and set a new balance
- [ ] Investments, cost basis, all-time return, unrealized gain. Partly: net
      contribution only
- [ ] Book value, period gain and return on investment for accounts tracked by
      holdings
- [ ] Negative cash warning that opens the day it started
- [ ] Missing-data notices
- [ ] Contribution limit card
- [ ] Chart markers for days with activities or snapshots
- [ ] Holdings, with type and closed filters
- [ ] Activities: page, edit, duplicate, delete, see all. Partly: the last 10,
      read-only
- [ ] Add a transaction, import or transfer holdings into the account
- [ ] Recalculate history
- [ ] Snapshot history: add, edit, delete, fix an invalid date

**Portfolios**

- [ ] List, create, edit, delete, and repair links to deleted accounts

**Contribution limits**

- [ ] Current, upcoming and past limits, with progress and days left
- [ ] Add, edit and delete: name, amount, year, dates, accounts
- [ ] Repeat every year, with projected limits
- [ ] Detail: what counts, what doesn't and why. Include or exclude a
      contribution

## Performance

- [x] Cumulative return for everything or one account
- [x] Time-weighted, money-weighted and simple returns, with the reason when one
      is missing
- [x] Calculation warnings
- [ ] Specific month, year or date range. Remember the period
- [ ] Change the return method on the page. Partly: in Settings only
- [ ] How a return was calculated. Partly: gain, start and end only
- [ ] Several charts: add, duplicate, move, remove, remembered
- [ ] Compare accounts, portfolios and benchmarks, with benchmark search
- [ ] Money-weighted benchmark that replays your deposits
- [ ] Hide, show or remove a line. Table of compared returns, with volatility
      and drawdown (wide)
- [ ] Gain breakdown: unrealized, realized, income, currency, fees, taxes
- [ ] Volatility and drawdown. The bridge returns both; the page doesn't show
      them
- [ ] Worst drop, risk against return, Sharpe, Sortino and Calmar
- [ ] Risk-free rate
- [ ] Monthly returns: full grid on wide, one year at a time on iPhone
- [ ] Realized gains: totals, by month, by symbol, down to each sale

## Insights

- [ ] Show a portfolio, one account or several
- [ ] Choose and order the 15 widgets. Resize them (wide). Reset the layout
- [ ] Value, currency exposure, cash, invested share, book cost, unrealized gain
- [ ] Allocation by account, class, region and sector, with drill-down
- [ ] Treemap by day's change, gain or return
- [ ] Top movers, concentration, holdings donut
- [ ] Current against target
- [ ] Explorer by allocation, account, sector, region, risk, type, currency and
      custom group, down to the holding

## Allocation targets

- [ ] Create, edit and delete targets, for everything, a portfolio or an account
- [ ] Start from the current allocation, an example or nothing
- [ ] Weights with locks. Drift tolerance, limits and exclusions
- [ ] Drift by category and by holding
- [ ] Worksheet: invest cash or rebalance, accounts, cash per account, planned
      deposit, securities, amounts by value, share or units
- [ ] Impact, warnings and review by account
- [ ] Draft kept on the device. Notice when prices moved
- [ ] Export to CSV, and copy for a spreadsheet

## Income

- [ ] This year, last year or all time, with growth and monthly average
- [ ] Dividends and interest, by currency and by account
- [ ] Monthly history against the previous year
- [ ] Top dividend sources
- [ ] Notice of currencies without a rate

## Goals

- [ ] List with totals, progress and status. Archived goals
- [ ] Create retirement, education, home, car, wedding or custom goals
- [ ] Edit, cover image, complete, archive, delete
- [ ] Fund from a share of each account, with warnings. Tax treatment for
      retirement
- [ ] Export the projection to CSV

**Savings goals**

- [ ] Target, date, contribution and expected return, with a live preview
- [ ] Gap or surplus, monthly amount needed, projected finish
- [ ] Projection with a range, and milestones

**Retirement**

- [ ] Traditional or FIRE plan. Verdict, today's or future money
- [ ] Projected against required, other goals on the chart, FIRE milestones
- [ ] Spending covered at retirement and over time. Year-by-year table
- [ ] Spending items, income streams, pension funds, assumptions, withdrawal
      taxes
- [ ] Six stress tests, market simulation, two sensitivity maps, crash timing
- [ ] Guides

## Spending

**Dashboard page**

- [x] Spent in a period, against the prior one, with stepping
- [ ] Bars with average and comparison. Partly: tapping one for its transactions
      needs the Transactions screen
- [x] Income, spending, saving and net
- [ ] Where it went, as a list or map. Partly: opening a category needs the
      Transactions screen
- [ ] Budget, events, recent activity and "worth a look" cards. Partly: they
      show their figures, but managing the budget, creating or opening an event,
      opening a transaction, creating rules and asking the assistant need their
      screens. Those links lead to the "not here yet" page
- [ ] Add an expense or income, or transfer. Partly: "Add transaction" opens the
      plain activity form

**Transactions**

- [ ] List with day totals, and running balance for one account
- [ ] Filter by status, date, account, type, amount, payee, category and event
- [ ] Net of the filtered and selected rows
- [ ] Editable grid (wide)
- [ ] Add and edit, with category, payee and event. Credit card types, paying a
      card, exchange rate
- [ ] Duplicate, reimburse, link transfers, link a loan payment, make recurring
- [ ] Set the category, payee or event from the row, and for several at once
- [ ] Split across categories
- [ ] Offers after a change: apply to similar transactions, or create a rule
- [ ] Ask the assistant to categorize

**Insights**

- [ ] Where I am: pace, change, cash flow, money flow diagram, category table
      and detail
- [ ] What changed: headline, trends, comparison
- [ ] When and where: heatmap, payees, events calendar (iPhone) or timeline
      (wide), event detail
- [ ] Recurring: cost, paid and left, calendar, review of found payments,
      inactive ones
- [ ] Recurring detail: history, price changes, edit, pause, cancel, merge, undo

**Budget**

- [ ] Plan against actual by month, with overrides and a default plan
- [ ] Income and savings targets, group buffers
- [ ] Copy another month. Revert one change or all
- [ ] Groups: add, rename, recolor, delete, move categories, reset
- [ ] Rollover with a starting balance

**Setup**

- [ ] Turn Spending on or off without losing data. Choose its accounts
- [ ] Categories: add, edit, exclude, merge with a preview, delete
- [ ] Event types and events. Tag transactions by date range
- [ ] Payees: search, edit, logo, merge, delete, suggestions with undo
- [ ] Rules: conditions, priority, live count, country presets, run again
- [ ] Prompt to import history

## Assistant

- [ ] Chat with streamed answers. Stop, copy, regenerate, edit a sent message
- [ ] Choose the provider and model. Thinking on or off
- [ ] Attach CSV, images and PDF. Pasted tables become a file
- [ ] Conversations: new, search, pin, delete
- [ ] Suggested questions. Errors that link to settings
- [ ] Result cards: accounts, activities, holdings, allocation, performance,
      valuation, income, goals, classifications, spending, budget, events,
      payees, recurring
- [ ] Cards that act: record one or several activities, import a CSV, classify
      an asset, categorize, create a rule, change payees, change recurring
      payments

## Connect and broker sync

- [ ] Sign in with Google or email code. Sign out
- [ ] Plans, and refresh after subscribing
- [ ] Warning when a different account connects to a profile
- [ ] Connections and their accounts, with status. Connect, manage and reconnect
      on the web
- [ ] Sync now, and once at startup
- [ ] Needs attention, and recent activity
- [ ] Review new accounts: name, group, tracking mode, Spending

## Device sync

- [ ] Turn on, or join existing devices
- [ ] Pair by QR code or typed code, and compare the security code
- [ ] Scan with the camera (iPhone, iPad)
- [ ] Approve replacing this profile's data, with a backup first
- [ ] Pause and resume. Sync on return, when back online and every minute
- [ ] Devices: rename, unpair, revoke
- [ ] Changes that couldn't sync: retry or dismiss. Sync report
- [ ] Recover: set up again, update keys, upload a fresh copy, reset
- [ ] Attention banner (iPhone)

## Profiles and locking

- [x] Unlock with a password or recovery code
- [x] Choose a profile at launch
- [ ] Create, rename, change the avatar. Partly: a new profile has no password,
      and iPhone has no way in yet
- [ ] Set, change or remove a password
- [ ] Show a recovery code, and reset a forgotten password with it
- [ ] Switch profile while the app is open. Partly: not on iPhone
- [ ] Delete, with a backup first, and retry an incomplete deletion
- [ ] Lock now, and after 5 minutes idle. Partly: lock now on iPad and Mac, not
      yet tried with a locked profile; no idle lock
- [ ] Lock on sleep, screen lock and user switch (Mac)
- [ ] Recover when the database or the profile list won't open: details,
      restore, start fresh. Partly: an error and the way back to profiles

## Backups and export

- [ ] Back up now. List, restore and delete backups. Open the folder (Mac)
- [ ] Restore from a file, with a password or recovery code
- [ ] Export a backup, protected by a password or not
- [ ] Reconnect notice after a restore
- [ ] Export everything as CSV or JSON, by date range, with archived accounts or
      not
- [ ] Export any of the 23 datasets on its own
- [ ] Cloud backups: set up with a recovery code, status, back up now, turn off,
      move to this device, unlock, new code, list, download, delete
- [ ] Restore straight from the cloud (Mac)

## Settings

**General and appearance**

- [x] Base currency, timezone, return method
- [x] Light, dark or system
- [ ] Region and formats. Partly: no search
- [ ] Formats per currency
- [ ] Language. Partly: follows the system, not the saved choice
- [ ] Exchange rates: list, add, edit, delete, history
- [ ] Database encryption on or off
- [ ] The eight themes, and the offer to switch to the mode a theme suits
- [ ] Font, or the theme's own
- [ ] Text size. Partly: follows the system, not the saved choice
- [ ] Gain and loss colors

**Market data**

- [ ] Providers. Partly: a read-only list
- [ ] Turn on or off, order, add from the catalog, API keys, details
- [ ] Update prices now, refresh full history
- [ ] Custom providers: JSON, web page, table or CSV; templates, secrets, live
      test, mapping, use as a fallback

**AI providers**

- [ ] Turn on, set the default, API key, custom address
- [ ] Models: fetch, search, add, and what they can do
- [ ] What data the assistant can read
- [ ] Advanced tuning

**Classifications**

- [ ] Browse. Add, edit and delete categories. Export. Migrate old data

**Agent access** (Mac)

- [ ] Turn on, start and stop the server, start with the app
- [ ] Tokens: create, permissions, expiry, remove
- [ ] Setup text for each client
- [ ] Activity log

**Add-ons**

- [x] List, turn on or off, remove, install from a file
- [x] Permissions and network approvals
- [x] Run add-on pages, and confirm external links
- [ ] Updates. Partly: no release notes or warning about breaking changes
- [ ] Store. Partly: no search, sorting, categories, details or ratings
- [ ] Sign-in that returns to an add-on
- [ ] Development servers (development builds)

**Data health**

- [ ] Issues by severity, with details and links to the fix
- [ ] Run checks again. Quick fixes. Dismiss and restore

**About**

- [ ] Docs, support, report an issue, privacy policy and terms. Partly: version,
      website and source only
- [ ] Database and log locations, with copy (Mac)

## Not to port

Nobody can reach these today, so their absence loses nothing: health thresholds,
full sync history and run details, conversation tags and renaming, creating or
importing a whole classification, and the unused spending chart components.

## Rules to move to Rust first

These figures and decisions are worked out in TypeScript. Moving a rule to Rust
before building its screen keeps both apps equal, and the web app should then
call the same code. Check first whether the core already has one. Paths start at
`apps/frontend/src`.

| Area              | Where the rules are today                                                                                                                                                                                                                                                                     |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Activities        | `lib/activity-final-amount.ts`, `lib/activity-charges.ts`, `lib/activity-restrictions.ts`, `lib/activity-utils.ts`, `pages/activity/hooks/use-sell-holdings.ts`                                                                                                                               |
| Transfers         | `pages/activity/components/transfer-link-utils.ts`, `pages/activity/transfer-review/transfer-review-utils.ts`, `pages/activity/utils/transfer-counterpart.ts`                                                                                                                                 |
| Import            | `pages/activity/import/utils/`: drafts, type and account matching, blockers, number and date formats                                                                                                                                                                                          |
| Accounts          | `pages/account/cash-audit.ts`, `pages/account/account-metrics.tsx`, `pages/account/use-balance-update.ts`, `pages/settings/contribution-limits/contribution-limit-projection.ts`                                                                                                              |
| Holdings, assets  | `lib/holding-performance.ts`, `pages/asset/asset-profile-holding.ts`, `pages/asset/asset-history-markers.ts`, `pages/asset/asset-utils.ts`                                                                                                                                                    |
| Loans             | `pages/asset/alternative-assets/lib/`, `pages/holdings/components/liability-overview-model.ts`                                                                                                                                                                                                |
| Net worth         | `pages/net-worth/components/utils.ts`, `pages/net-worth/components/net-worth-flow-utils.ts`                                                                                                                                                                                                   |
| Performance       | `pages/performance/`: `monthly-returns.ts`, `realized-gains.ts`, `performance-chart-series.ts`, `performance-view-model.ts`                                                                                                                                                                   |
| Insights, targets | `pages/insights/overview/allocation-derivations.ts`, `holdings-highlights.ts` and `insights-layout.ts` beside it; `pages/allocation-targets/components/`: presets, cash, amounts, export                                                                                                      |
| Goals             | `features/goals/retirement-planner/lib/dashboard-math.ts`, `features/goals/retirement-planner/lib/plan-adapter.ts`, `features/goals/components/goal-funding-shares.ts`                                                                                                                        |
| Spending          | `features/spending/lib/`: signs and cash flow, splits, money flow, roll-ups, change wording, periods, budget totals                                                                                                                                                                           |
| Connect, sync     | `features/wealthfolio-connect/lib/`, `features/wealthfolio-connect/providers/wealthfolio-connect-provider.tsx` (the whole sign-in flow), `features/devices-sync/utils/device-sync-status.ts`, `features/devices-sync/services/sync-service.ts`, `pages/settings/exports/use-cloud-backups.ts` |
| Assistant         | `features/ai-assistant/hooks/use-chat-import-session.ts`, `features/ai-assistant/hooks/use-chat-runtime.ts`, the tool helpers in `features/ai-assistant/components/tool-uis/`                                                                                                                 |
| Themes            | `themes/gain-colors.ts`, `themes/selection.ts`, `themes/text-size.ts`                                                                                                                                                                                                                         |

The rules behind the dashboard pages are in Rust: shared periods, the period's
gain and net worth change, pace, momentum and flow in `crates/core`, and the
Spending page's comparison, bars, categories, budget card, event card and recent
days in `crates/spending/src/dashboard`. The web app still runs its own copies.

Some messages are recognized by their English text, such as broker sync errors
and some performance warnings. The native app needs codes for those.

## Not checked

- Apart from the dashboard pages, neither app was run for this list, so small
  conditions may be missing. Go through each screen in the current app before
  ticking its last box.
- The detail for budgets, price import, loan sheets and the asset edit sheet
  comes mostly from their labels.
- Work merged to `main` after `7d5a4d216` isn't included.
