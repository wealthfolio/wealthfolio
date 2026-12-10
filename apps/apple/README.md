# Wealthfolio for Apple platforms (native)

This is a SwiftUI client built on the Rust core through the typed bridge in
`crates/native-bridge`. iPhone comes first. The same app shell also builds
for iPad and the Mac, but the Mac target is not a release target yet.

> **Status: the Swift code has never been compiled.** It was written in a
> Linux container without Xcode or a Swift toolchain. The Rust bridge and its
> generated Swift bindings were built and tested there. Everything in
> `App/` and `WealthfolioKit/Sources/WealthfolioKit` still needs its first
> build on a Mac, so expect small fixes. Swift 5 language mode is used, with
> strict concurrency reported as warnings, until it builds cleanly.

## Layout

```
apps/apple/
  project.yml                 XcodeGen spec (the .xcodeproj is generated, not committed)
  App/                        SwiftUI app shared by the iOS and macOS targets
    Shell/                    @main app, root view (launch → onboarding → tabs)
    Components/               amounts and gains (privacy-aware), states, period picker, chart
    Onboarding/ Dashboard/ Holdings/ Accounts/ Activities/ Performance/ Settings/
    Resources/                asset catalog; Localizable.xcstrings is generated here
  WealthfolioKit/             Swift package: bindings, session, view models, formatting
    WealthfolioBridgeFFI.xcframework                 generated
    Sources/WealthfolioBridge/WealthfolioBridge.swift   generated
  Localization/native/en.json strings only the native app uses
  scripts/
    build-xcframework.sh      Rust → XCFramework and Swift bindings (macOS)
    generate-swift-bindings.sh  bindings only (any host)
    generate-string-catalog.py  web locales → Localizable.xcstrings
    generate-icons.py         web's Phosphor icons → Assets.xcassets/Phosphor (committed)
```

## Build and run on a Mac

Prerequisites:

- Xcode 26 or later, with the iOS 26 SDK.
- `rustup`. The toolchain is pinned by the repository's `rust-toolchain.toml`.
- XcodeGen (`brew install xcodegen`).
- Python 3.

Steps, from the repository root:

1. Build the bridge for every Apple target and generate the Swift bindings
   (about 10 minutes the first time):

   ```sh
   apps/apple/scripts/build-xcframework.sh   # add --debug for a faster debug build
   ```

2. Generate the String Catalog from the web locales:

   ```sh
   python3 apps/apple/scripts/generate-string-catalog.py
   ```

3. Generate the Xcode project and open it:

   ```sh
   cd apps/apple && xcodegen generate && open Wealthfolio.xcodeproj
   ```

4. Set up signing for each target under Signing & Capabilities:
   1. Choose your team.
   2. The bundle identifiers (`com.teymz.wealthfolio.native` and `.mac`) are
      placeholders. The bundle identifier also picks the data folder and the
      keychain namespace, so these builds never touch the desktop app's data.

5. Run the `Wealthfolio-iOS` scheme on an iPhone simulator. `Wealthfolio-macOS`
   builds the same shell for the Mac.

Package tests (formatting and dates), after step 1:

```sh
cd apps/apple/WealthfolioKit && swift test
```

Right-to-left check: in Edit Scheme → Run → Options, set App Language to
Arabic. Or pass `-AppleLanguages "(ar)"` as a launch argument.

### If the link step fails

The Rust static library calls Security, SystemConfiguration and
CoreFoundation. `Package.swift` links them. If the linker reports other
missing symbols, add the missing system framework or library to the
`WealthfolioBridge` target's `linkerSettings`.

## How it fits together

- **Data.** `CoreSession.open()` opens the core off the main thread with
  Application Support/`<bundle id>` as `data_dir`: the desktop app's data
  folder and layout (`profiles.json`, `app.db`, `profiles/<id>/`). The bridge
  opens it through the core's `ProfileRegistry`, so profiles, encrypted
  databases and profile passwords work as on desktop. The Mac app is not
  sandboxed, like the desktop DMG.
- **Calls and events.** Each view model calls the generated async API. The
  core's progress events (`CoreEventListener`) arrive as an `AsyncStream`.
  `AppModel` turns "portfolio updated" into a `dataVersion` bump, and each
  screen reloads on it with `.task(id:)`.
- **No business logic in Swift.** Every figure comes from the bridge,
  including period ranges, period gain and the presented-return fallback.
  Swift only formats, orders and filters rows.
- **Privacy mode.** Hide balances is a per-device preference in
  `UserDefaults`, like the web app's local setting. Percentages stay visible,
  as on the web.
- **Strings.** All strings come from `Localizable.xcstrings`, generated from
  `apps/frontend/src/i18n/locales`. Keys keep the web form
  (`dashboard:total_value`), and `native:…` keys come from
  `Localization/native/en.json`. Layout uses leading and trailing edges, so
  Arabic mirrors automatically.

## Screens in this first set

| Screen | What it shows |
| --- | --- |
| Onboarding | Base currency and timezone, saved through the core. |
| Dashboard | Total value, period gain and return, scrubbable value chart with period selector and haptics, accounts with value and period performance. |
| Holdings | List with value, total return and weight, segment and search filters. Holding detail has key figures and price history. |
| Accounts | Grouped list. Detail has value, chart, performance and recent activities. Create, edit and delete. Broker-linked accounts are edited on desktop. |
| Activities | Paged list with search. Add, edit and delete for buy, sell, dividend, interest, deposit, withdrawal, fee and tax, with symbol search. |
| Performance | Portfolio or account, period selector, cumulative return chart, time-weighted, money-weighted and return-on-cost returns. |
| Settings | Base currency, timezone, appearance, return method, privacy, accounts, market data provider status, about. |

## Next steps

**Deferred features:** device sync, AI assistant, spending, goals, CSV and
broker imports, add-ons, alternative assets, transfers and splits in the
activity form, market data provider settings (API keys, priority), profiles
and database encryption.

**Logic that still lives in TypeScript and should move to Rust before the
native screens use it:**

- Per-holding base-currency percentages
  (`apps/frontend/src/lib/holding-performance.ts`).
- Merging open and closed rows for asset detail
  (`pages/asset/asset-profile-holding.ts`).
- Account metrics on the account page (`account-metrics.tsx`).
- Monthly and yearly return tables (`monthly-returns.ts`).
- The trade total shown while typing (`lib/activity-final-amount.ts`).

The native app currently shows the core's own percentages and amounts.

**Translations and localization:**

- The strings in `Localization/native/en.json` need the same locales as the
  web app.
- Language follows the system (per-app language in iOS Settings), not the
  stored `language` setting.
