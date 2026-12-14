# wealthfolio-native-bridge

A typed [UniFFI](https://mozilla.github.io/uniffi-rs/) bridge from the core
services to the native Apple apps in `apps/apple`. Swift gets generated,
typed bindings with async methods. No JSON crosses the boundary.

## What it does

- **Profiles and database.** Opens the desktop app's profile registry in
  `data_dir` (`src/profiles.rs`): the only profile opens by itself unless it
  is locked, as at desktop startup; otherwise the app names the profile and
  its password. The profile's database then opens with the desktop app's
  steps, shared through `storage-sqlite`: the `DatabaseOwner` lock, the
  encryption marker (`creation_policy`), `KeychainKeyProvider`, migrations
  with a pre-migration backup (`migrate_and_create_pool`), and the write
  actor.
- **Services.** Builds the core service graph in `src/context.rs`. It follows
  `apps/tauri/src/context/providers.rs::build_context` step for step, but
  builds only the services the first native screens use.
- **Runtime.** Owns one multi-threaded Tokio runtime. Every exported async
  method runs on it, whichever executor awaits it.
- **Secrets.** The desktop app's keychain store, `wealthfolio-keyring-store`,
  under the app's bundle identifier: the login keychain on macOS and the
  data-protection keychain on iOS, with the same entry names.
- **Events.** Domain events are debounced into batches. New assets are
  enriched, then the batch runs as a portfolio job planned by
  `wealthfolio_core::events::plan_portfolio_job`. Swift receives job progress
  through the `CoreEventListener` callback interface. Events carry only ids
  and codes.
- **Presentation rules.** `src/presentation.rs` ports rules the web app
  computes in TypeScript, so Swift does not re-implement them:
  - chart period ranges
  - period gain
  - the presented-return fallback
  - the one-year annualized rule

## API

`WealthfolioCore` (`src/api.rs`, with the dashboard pages in `src/dashboard.rs`,
`src/net_worth.rs` and `src/spending.rs`) exposes the methods below. Each one names the
desktop command it mirrors.

| Area | Methods |
| --- | --- |
| Lifecycle | `open(config)`, `set_event_listener`, `release_for_exit` |
| Settings | `get_settings`, `update_settings` (recalculates on base currency or timezone change), `period_range` |
| Accounts | `list_accounts`, `list_portfolio_accounts`, `get_account`, `create_account`, `update_account`, `delete_account` |
| Portfolio | `get_current_valuation`, `get_valuation_history`, `get_performance`, `get_account_performances`, `get_group_performances`, `get_holdings`, `get_holding`, `get_price_history`, `refresh_portfolio` |
| Dashboard | `today`, `portfolio_period`, `spending_period`, `get_dashboard_valuation`, `list_saved_portfolios`, `get_dashboard_goals` |
| Net worth | `get_net_worth`, `get_net_worth_history` (with each row's change, the pace and the momentum), `get_net_worth_trend`, `get_net_worth_flow`, `get_investment_classes`, `get_class_holdings`, `get_mortgage_links`, `link_mortgage` |
| Spending | `is_spending_enabled`, `get_spending_overview`, `get_budget_card`, `get_recent_spending`, `get_spending_event` |
| Activities | `search_activities`, `get_activity`, `create_activity`, `update_activity`, `trade_total`, `delete_activity`, `search_symbols` |
| Market data | `get_market_data_providers` |

How values cross the boundary:

- Amounts are exact decimal strings, lifted to `Foundation.Decimal` on the
  Swift side (`uniffi.toml`).
- Calendar dates are `YYYY-MM-DD` strings.
- Core enums are exported as UniFFI remote types. A variant added in the core
  breaks this crate's build instead of drifting silently.

## Checks

```sh
CONNECT_API_URL=http://test.local cargo test --locked -p wealthfolio-native-bridge
cargo clippy --locked -p wealthfolio-native-bridge --all-targets --all-features -- -D warnings
apps/apple/scripts/generate-swift-bindings.sh /tmp/bindings   # any host
```

The contract tests in `src/contract_tests.rs` open a temporary database with
real migrations and services. They create accounts and activities, and check
that the bridge returns the same values as the services it wraps. They run
with market data disabled, so they make no network requests.

## Architecture impact

This crate adds a third host next to `apps/tauri` and `apps/server`.

**Unchanged**

- Persistence and migrations. The bridge runs the existing migrations; there
  is no schema change.
- Provider settings and network calls. The bridge reaches market data
  providers the same way and on the same triggers as desktop. Network access
  can be disabled per core (`market_data_enabled: false`).
- Secret storage. Secrets stay in the platform keychain, through the same
  store as desktop. Nothing is written in plaintext.
- Ownership of business logic. All logic stays in the core.

**Shared with the desktop and server apps, instead of copied**

- `crates/core`: `events::plan_portfolio_job` and `plan_asset_enrichment`,
  used by all three hosts' event workers. Desktop now also ignores empty ids
  and passes ids sorted, as the server already did.
- `crates/storage-sqlite`: `KeychainKeyProvider`, the encryption marker
  (`encryption_marker`, `creation_policy`, `record_encryption_state`) and
  `migrate_and_create_pool`, moved from `apps/tauri` unchanged.
- `crates/keyring-store`: the desktop app's keychain store, moved from
  `apps/tauri/src/secret_store` unchanged, with its tests and CI job.

**Duplicated, to extract later**

The service-graph construction and the thin command layer (scope resolution,
date parsing, choosing between single-account and multi-account calls) live
only inside the app crates. This crate repeats the subset it needs.

The smallest extraction would be two steps:

1. Add a `crates/app-context` crate (or a module in `storage-sqlite`) that
   builds the shared service graph from a pool, writer, secret store and event
   sink. Each host keeps only its own extras: AI environment, Connect, device
   sync.
2. Move the per-command scope logic (`resolve_holdings_scope`, the performance
   scope branch, `resolve_current_valuation_scope`) into the portfolio
   services.

Both steps change `apps/tauri` and `apps/server`, so they belong in their own
behavior-preserving PR.

**Not built here (deferred with their screens)**

AI, spending, limits, health, broker and device sync, exports, and profile
management (create, rename, delete, change password). The bridge opens
existing profiles; managing them stays on desktop for now.
