# wealthfolio-native-bridge

A typed [UniFFI](https://mozilla.github.io/uniffi-rs/) bridge from the core
services to the native Apple apps in `apps/apple`. Swift gets generated,
typed bindings with async methods. No JSON crosses the boundary.

## What it does

- **Database.** Opens `<data_dir>/app.db` with the same steps the desktop app
  takes: it holds the `DatabaseOwner` lock, bootstraps the file, runs the
  `storage-sqlite` migrations with a pre-migration backup, and spawns the write
  actor. The app passes an App Group container as `data_dir`, so a future
  widget can open the same file.
- **Services.** Builds the core service graph in `src/context.rs`. It follows
  `apps/tauri/src/context/providers.rs::build_context` step for step, but
  builds only the services the first native screens use.
- **Runtime.** Owns one multi-threaded Tokio runtime. Every exported async
  method runs on it, whichever executor awaits it.
- **Secrets.** `src/secrets.rs` is a Keychain `SecretStore`. It uses the
  credential-store crates the Tauri app already ships on Apple platforms: the
  login keychain on macOS and the data-protection keychain on iOS. Service
  names come from the core's `format_service_id`, so existing key constants
  keep their persisted names. The bridge never encrypts a new database. It
  opens an existing encrypted one only if the key is already in the keychain
  under `DATABASE_KEY_SECRET`.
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

`WealthfolioCore` (`src/api.rs`) exposes the methods below. Each one names the
desktop command it mirrors.

| Area | Methods |
| --- | --- |
| Lifecycle | `open(config)`, `set_event_listener`, `close` |
| Settings | `get_settings`, `update_settings` (recalculates on base currency or timezone change), `period_range` |
| Accounts | `list_accounts`, `list_portfolio_accounts`, `get_account`, `create_account`, `update_account`, `delete_account` |
| Portfolio | `get_current_valuation`, `get_valuation_history`, `get_performance`, `get_account_performances`, `get_holdings`, `get_holding`, `get_price_history`, `refresh_portfolio` |
| Net worth | `get_net_worth`, `get_net_worth_history` (with the period's change, on the web tab's rules) |
| Activities | `search_activities`, `get_activity`, `create_activity`, `update_activity`, `delete_activity`, `search_symbols` |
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

- Desktop and server behavior. Neither app is modified.
- Persistence and migrations. The bridge runs the existing migrations; there
  is no schema change.
- Provider settings and network calls. The bridge reaches market data
  providers the same way and on the same triggers as desktop. Network access
  can be disabled per core (`market_data_enabled: false`).
- Secret storage. Secrets stay in the platform keychain. Nothing is written
  in plaintext.
- Ownership of business logic. All logic stays in the core.

**Added in `crates/core`**

- `events::plan_portfolio_job` and `events::plan_asset_enrichment`. This is
  the server's copy of the planner. The two app copies have already drifted:
  only the server ignores empty ids.
- The desktop and server apps do not use it yet.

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

AI, spending, goals, limits, health, broker and device sync, addons, exports,
and profiles. The native app uses a single database and no profile registry.
