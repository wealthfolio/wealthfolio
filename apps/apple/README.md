# Wealthfolio for Apple platforms (native)

This is a SwiftUI client built on the Rust core through the typed bridge in
`crates/native-bridge`. It is meant to replace the Tauri app on iPhone, iPad and
the Mac. The structure, the rules for new work and what is left before release
are in [Native Apple app](../../docs/architecture/native-apple-app.md).

> **Status: in development, not released.** It builds with Xcode 27.2 and has
> run on an iPhone, the iPhone simulator and a Mac. No CI job builds the Swift
> code yet. Swift 5 language mode is used, with strict concurrency reported as
> warnings.

## Layout

```
apps/apple/
  project.yml                 XcodeGen spec (the .xcodeproj is generated, not committed)
  App/                        SwiftUI app shared by the iOS and macOS targets
    Shell/                    @main app, root view (launch → onboarding → tabs)
    Components/               Theme (what screens draw with), cards, amounts and gains (privacy-aware), states, period picker, chart
    Themes/                   theme tokens, the active theme (ThemeStore); GeneratedThemes.swift is generated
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
    generate-themes.py        web's theme definitions → App/Themes/GeneratedThemes.swift (committed)
    check.sh                  every check in one run: themes, design ratchet, Swift and Rust tests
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

3. Build the page that hosts add-ons. It needs the repository's packages
   (`pnpm install --frozen-lockfile`), and the app doesn't build without it:

   ```sh
   apps/apple/scripts/build-addon-host.sh
   ```

4. Generate the Xcode project and open it:

   ```sh
   cd apps/apple && xcodegen generate && open Wealthfolio.xcodeproj
   ```

5. Set up signing for each target under Signing & Capabilities:
   1. Choose your team.
   2. The bundle identifiers (`com.teymz.wealthfolio.native` and `.mac`) are
      placeholders. The bundle identifier also picks the data folder and the
      keychain namespace, so these builds never touch the desktop app's data.

6. Run the `Wealthfolio-iOS` scheme on an iPhone simulator. `Wealthfolio-macOS`
   builds the same shell for the Mac.

Package tests (formatting, dates and the activity form), after step 1:

```sh
cd apps/apple/WealthfolioKit && swift test
```

Right-to-left check: in Edit Scheme → Run → Options, set App Language to Arabic.
Or pass `-AppleLanguages "(ar)"` as a launch argument.

### If the link step fails

The Rust static library calls Security, SystemConfiguration and CoreFoundation.
`Package.swift` links them. If the linker reports other missing symbols, add the
missing system framework or library to the `WealthfolioBridge` target's
`linkerSettings`.

## How it fits together

- **Data.** `CoreSession.open()` opens the core off the main thread with
  Application Support/`<bundle id>` as `data_dir`: the desktop app's data folder
  and layout (`profiles.json`, `app.db`, `profiles/<id>/`). The bridge opens it
  through the core's `ProfileRegistry`, so profiles, encrypted databases and
  profile passwords work as on desktop. The Mac app is not sandboxed, like the
  desktop DMG.
- **Calls and events.** Each view model calls the generated async API. The
  core's progress events (`CoreEventListener`) arrive as an `AsyncStream`.
  `AppModel` turns "portfolio updated" into a `dataVersion` bump, and each
  screen reloads on it with `.task(id:)`.
- **No business logic in Swift.** Every figure comes from the bridge, including
  period ranges, period gain and the presented-return fallback. Swift only
  formats, orders and filters rows.
- **Privacy mode.** Hide balances is a per-device preference in `UserDefaults`,
  like the web app's local setting. Percentages stay visible, as on the web.
- **Strings.** All strings come from `Localizable.xcstrings`, generated from
  `apps/frontend/src/i18n/locales`. Keys keep the web form
  (`dashboard:total_value`), and `native:…` keys come from
  `Localization/native/en.json`. Layout uses leading and trailing edges, so
  Arabic mirrors automatically.

## Rules a screen follows

Each has a test to copy from in `WealthfolioKit/Tests`.

- **Number entry.** A number the user edits goes through `DecimalField`
  (`DecimalText` and `DecimalDraft` in the Kit). It opens on the stored value
  with every digit, reads what is typed in the app's number format, and writes
  only when the user edits. Text that is not a number keeps Save off.
  `DecimalTextTests`, `ActivityEditRoundTripTests`.
- **The latest request wins.** Cancelling a task does not stop a call already in
  the core, so a model counts its loads and keeps an answer only if no newer
  load started. Use `LoadablePart` for a part of a page; a paged list follows
  `ActivitiesModel`. Show "nothing here" only after a load succeeded.
  `LoadablePartTests`, `ActivitiesModelTests`.
- **A detail screen holds an identity, not a copy.** It takes the record it was
  opened with and where it came from (the scope), and finds it again on each
  reload. `HoldingDetailModelTests`.
- **Base amounts go with base ratios.** A holding's `…Pct` fields match its
  local amounts; beside a base-currency amount use `baseRatios`. The design
  ratchet fails on the local ones.
- **Opening is all or nothing.** `AppModel.start` keeps the session only once
  the profile and settings are read, and closes the database again when one of
  those fails. `AppModelTests`.
- **Fakes.** `FakeCore` in `TestSupport.swift` answers from closures; tests that
  need real answers open the core on an empty folder, as
  `ActivityEditRoundTripTests` does.

Run `apps/apple/scripts/check.sh` before a commit, and with `--build` before a
push. The design ratchet (`pnpm ui:design-ratchet`) counts text sizes in points
and colours that bypass the theme in `App/`, per file, and fails when a file
gains one.

## Screens

| Screen      | What it shows                                                                                                                                    |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Onboarding  | Base currency and timezone, saved through the core.                                                                                              |
| Dashboard   | Investments: total value, period gain and return, scrubbable chart, shared periods, saved portfolio, accounts, top holdings and goals.           |
| Holdings    | List with value, total return and weight, segment and search filters. Holding detail has key figures and price history.                          |
| Accounts    | Grouped list. Detail has value, chart, performance and recent activities. Create, edit and delete. Broker-linked accounts are edited on desktop. |
| Activities  | Paged list with search. Add, edit and delete for buy, sell, dividend, interest, deposit, withdrawal, fee and tax, with symbol search.            |
| Performance | Portfolio or account, period selector, cumulative return chart, time-weighted, money-weighted and return-on-cost returns.                        |
| Net Worth   | The dashboard's second page: breakdown with changes, flow, category detail, monthly pace and momentum.                                           |
| Spending    | The third page, when Spending is turned on: cash flow, bars, categories, budget, recent activity and events.                                     |
| Add-ons     | Store, installed add-ons and their pages. See [docs/addons.md](docs/addons.md).                                                                  |
| Profiles    | Choosing a profile and entering its password at launch.                                                                                          |
| Settings    | Base currency, timezone, region and formats, appearance, return method, privacy, accounts, add-ons, market data provider status, about.          |

## Next steps

**Features:** see the
[parity list](../../docs/architecture/native-apple-parity.md).

**Logic that still lives in TypeScript** should move to Rust before the native
screens use it. See
[the rules by area](../../docs/architecture/native-apple-parity.md#rules-to-move-to-rust-first).
The native app currently shows the core's own percentages and amounts.

**Translations and localization:**

- The strings in `Localization/native/en.json` need the same locales as the web
  app.
- Language follows the system (per-app language in iOS Settings), not the stored
  `language` setting.
