# Native Apple app

Status: draft, 13 December 2026. The app runs on iPhone and Mac from this
branch, but it is not released.

This document describes how the SwiftUI app for iPhone, iPad and Mac is built
and the rules new work on it follows. The reasons for going native, and the
options that were turned down, are in the separate direction document of 9
December 2026. Build steps are in the
[app's README](../../apps/apple/README.md).

Each section says what exists today and what is proposed. "Proposed" means not
built yet.

## Decisions

| Decision                                                                                                              | State    |
| --------------------------------------------------------------------------------------------------------------------- | -------- |
| The native app replaces the Tauri app on iPhone, iPad and Mac. Windows, Linux, Android and web keep the React app.    | Decided  |
| Business logic stays in Rust. Swift formats, orders and filters.                                                      | Decided  |
| Swift reaches the core through a typed UniFFI bridge, [`crates/native-bridge`](../../crates/native-bridge/README.md). | Built    |
| The app opens existing profiles and databases in place. There is no import step.                                      | Built    |
| The Mac app ships outside the Mac App Store: Developer ID, notarized, not sandboxed.                                  | Decided  |
| Mac updates keep the existing update address and signing key, not Sparkle.                                            | Decided  |
| Add-ons run in a web view using the web app's own host code. See [add-ons](../../apps/apple/docs/addons.md).          | Built    |
| Screens follow the Signature theme, with Phosphor icons and the web app's translations.                               | Built    |
| The rules below for tokens, components, the ratchet, routes, refreshes, tests and performance.                        | Proposed |

[Open questions](#open-questions) lists what still needs a decision.

## Code structure

```
apps/apple/App/            SwiftUI views, one folder per feature
        │
WealthfolioKit             view models, formatting, the open core session
        │
WealthfolioBridge          generated Swift bindings
        │
crates/native-bridge       typed calls, profile opening, event worker
        │
crates/core and others     all rules, calculations and storage
```

| Layer                  | Owns                                                                          | Must not                                                             |
| ---------------------- | ----------------------------------------------------------------------------- | -------------------------------------------------------------------- |
| `App/`                 | Layout, navigation, gestures, presentation state such as "is this sheet open" | Call the core. Two views do today; move those calls to their models. |
| `WealthfolioKit`       | Loading, errors, filters, sorting, form state, text and number formatting     | Import SwiftUI, or derive a financial figure                         |
| `crates/native-bridge` | Types that cross to Swift, and choosing which core service answers a call     | Hold rules the web app also needs                                    |
| `crates/core`          | Everything else                                                               | Know which app is calling                                            |

Rules:

- If a screen needs a figure the core doesn't return, add it to the core. The
  README lists the rules that still live in TypeScript.
- `presentation.rs` in the bridge holds copies of rules the web app computes in
  TypeScript, such as period ranges and period gain. Move them to `crates/core`
  when the web app can call them. Until then, change both copies together.
- Add a Swift package or an architecture framework only when a concrete problem
  needs it. One app, one package and Observation cover the current code.

### Shared startup

The bridge builds its services in `context.rs`, following Tauri's
`context/providers.rs` by hand. Each feature that needs a new service has to be
wired in both, and the server has a third copy. Move the common part into one
shared builder before adding sync, spending or the assistant. This changes
`apps/tauri` and `apps/server`, so it goes in its own pull request with no
change in behavior.

## Navigation

**Today.** Three types describe destinations: `AppTab`, `MoreDestination` and
`DesktopDestination`. The phone and Mac shells each have their own
`open(appRoute:)`, which matches strings. Rows push views directly with
`NavigationLink { … }`, so nothing outside a screen can open a holding or an
account.

**Proposed.** One `Route` type in `WealthfolioKit`:

```swift
public enum Route: Hashable {
    case dashboard, insights, holdings, activities, goals, assistant, connect
    case holding(id: String)
    case account(id: String)
    case settings(SettingsPage?)
    case addon(AddonPageLink)
}
```

- Each tab or sidebar section has a `NavigationStack(path:)` and one
  `navigationDestination(for: Route.self)`.
- One function turns a web path (`/holdings/…`) into a `Route`. Add-on links and
  deep links both use it, on every device.
- Routes carry IDs, not loaded records. The screen loads its own data, so a link
  works from anywhere.
- The shells differ only in how they present the top-level routes: tabs and the
  More drawer on iPhone, a sidebar on iPad and Mac.

## Data and refreshes

Rust owns the data. A screen's view model holds only what it last loaded, as a
`LoadState`.

**Today.** `AppModel.dataVersion` is one counter. It goes up when the core
finishes or fails a portfolio update, and when a screen saves something. Every
screen on display reloads when it changes, whatever changed. Saving an activity
also reloads it twice: once after the save and once after the recalculation.

**Proposed.** One counter per area:

| Area         | Raised by                                                     | Read by                                   |
| ------------ | ------------------------------------------------------------- | ----------------------------------------- |
| `portfolio`  | Portfolio update completed or failed                          | Dashboard, holdings, performance, details |
| `accounts`   | Account saved or deleted                                      | Account lists and pickers                 |
| `activities` | Activity saved or deleted                                     | Activity lists                            |
| `goals`      | Goal saved, or a portfolio update (it refreshes the progress) | Goals                                     |

- A screen observes only the areas it shows.
- Settings are already a separate observable value and need no counter.
- A device sync pull can change any table, so it raises every area.
- Account and activity writes already reach the core's event worker, which runs
  the recalculation. Before adding a screen for anything else, check whether its
  core service emits an event. Goals don't today.

Two existing behaviors to keep: a reload keeps the old data on screen until the
new data arrives, and a cancelled load is not shown as an error.

## Design system

### Tokens

**Today.** [`Theme.swift`](../../apps/apple/App/Components/Theme.swift) holds
colors copied by hand from the Signature theme. The copy is already wrong in one
place: Net Worth uses Classic's gold (`#AD8301`, dark `#D0A215`) instead of
Signature's (`#AA8C3E`, dark `#D4B66A`). There are tokens for one radius and one
inset, and none for type or spacing.

**Proposed.**

- Extend [`theme-generate.mjs`](../../apps/frontend/scripts/theme-generate.mjs)
  to write the Swift colors from the same theme definitions. Commit the output,
  so `pnpm themes:check` catches a stale copy on any machine.
- Keep role names the same as on the web: `gain`, `loss`, `success` and
  `destructive` stay separate even where the colors match.
- Write the type, spacing and radius scales by hand in Swift. They follow
  Apple's text styles, not the web's sizes, so that text grows with the user's
  setting.
- Large figures, such as the portfolio total, use a scaled size. Today they are
  fixed at 34 or 36 points and ignore the setting.

### Components

Use Apple's control when there is one: lists, forms, sheets, menus, search,
pickers, tab bar and toolbar. Build our own only for what Apple doesn't have:

- card, section title, small label above a figure
- amount, gain and percentage text, which hide themselves in privacy mode
- value chart
- account and ticker rows
- period picker
- amount and currency fields
- empty, loading and error states

Most of these exist in `App/Components`. None has a preview. Each one needs
previews for light, dark, the largest text size, Arabic, hidden amounts and its
empty or error state.

### Ratchet

Extend [`design-ratchet.mjs`](../../scripts/design-ratchet.mjs) to cover
`apps/apple/App`. It already fails a pull request that adds a hard-coded style
to the web code. Count these outside the theme files:

| Counted                                      | Uses today |
| -------------------------------------------- | ---------- |
| Fixed font sizes, `.font(.system(size: …))`  | 7          |
| Hard-coded corner radii                      | 8          |
| Colors built from a hex value                | 1          |
| SF Symbols (the app uses Phosphor icons)     | 0          |
| Text written in code instead of translations | 0          |

Remove the existing uses in the same change, so every count starts at zero.
Padding is left out: 67 lines use a number, and many of them are fine.

## Language, accessibility and settings

- Text comes from the web's translation files. The 98 strings only the native
  app uses exist in English only and need the other 10 languages before release.
- Layouts use leading and trailing edges. Check every screen in Arabic.
- A screen is finished when VoiceOver reads it in a sensible order, it works at
  the largest text size, and Reduce Motion is respected.
- Values go through `ValueFormatter`, so currency, region and privacy mode
  behave the same everywhere.
- Settings stored in the database are shared with the desktop app. If the native
  app doesn't support one yet, such as gain and loss colors or text size, it
  must leave the stored value alone.

## Testing

| Layer                  | What it proves                                                                     | Today    |
| ---------------------- | ---------------------------------------------------------------------------------- | -------- |
| Bridge, Rust           | The bridge returns what the core services return, and errors keep their type       | 25 tests |
| View models, Swift     | Loading, errors, filters, form rules and refreshes, using a fake core              | None     |
| Formatting, Swift      | Amounts, gains, dates and privacy mode                                             | 5 tests  |
| Components, screenshot | The shared components in light, dark, large text and Arabic                        | None     |
| Whole app, UI test     | First launch, unlock, add an activity, open a holding, and opening a Tauri profile | None     |

- Prefer a Rust test whenever the behavior is in Rust.
- View models already take `any WealthfolioCoreProtocol`, so a fake core needs
  no new structure.
- Take screenshots of components, not whole screens. Whole-screen images change
  too often to be useful.
- UI tests run on a copied demo database, using the debug-only
  `-WealthfolioDataDirectory` launch argument.
- Never compare a figure with a value worked out in Swift. Compare it with what
  the core returns for the same database.

## Continuous integration

**Today.** Nothing builds the Swift code. The PR check sorts `apps/apple` files
into the group that runs the web checks. The bridge's Rust tests run with the
rest of the workspace.

**Proposed.** An `apple` group in
[`ci_changes.py`](../../.github/scripts/ci_changes.py), raised by `apps/apple/`,
`crates/` and the web translation and theme files, and one macOS job that:

1. builds the bridge in debug for the simulator and the Mac
2. builds both app targets
3. runs the Swift package tests
4. checks formatting with `swift-format`, which comes with Xcode

`build-xcframework.sh` always builds four targets, so it needs an option to
build only those two. Check first that GitHub's macOS image has an Xcode with
the iOS 26 SDK. UI tests can start as a manual or nightly job and join the PR
check once they are reliable.

Move the package and the app to Swift 6 mode in the same step. Threading
mistakes then fail the build instead of showing as warnings. The generated
bindings stay in Swift 5 mode.

## Performance

Measure a release build on a real iPhone, with one large demo database that
doesn't change between runs. Debug timings say little: the core's calls for the
All period took about three times as long in a debug build.

| Moment                                     | What to record                         |
| ------------------------------------------ | -------------------------------------- |
| Launch to the first dashboard figures      | Time, and how much of it is the core   |
| Opening a tab for the first time           | Time to content                        |
| Switching the dashboard to the All period  | Time, and frames dropped while drawing |
| Scrolling long activity and holdings lists | Dropped frames                         |
| Saving an activity                         | Time until the new totals show         |

- Add signposts at these points. There are none today. They must carry no names
  or amounts.
- Set the limits from the first measurements, not before.
- The one baseline so far, on a Mac: the dashboard's six core calls for the All
  period (1,354 points) took about 0.25 s together in a release build and 0.7 s
  in debug. Nothing has been measured on an iPhone.
- Run long reads off the main thread. The bridge already does this for exported
  async calls.

## Replacing the Tauri app

This part carries the most risk: it touches people's real data.

| Step                          | State                                                                                                                                           |
| ----------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Same profiles and databases   | Built, through the core's `ProfileRegistry` and the shared encryption code                                                                      |
| Same app identity             | Not done. The app uses placeholder IDs so it can't touch real data. The release must use `com.teymz.wealthfolio`.                               |
| Reading Tauri's keychain keys | **Untested.** If macOS or iOS refuses, encrypted databases won't open. Test with the real signing identity before building anything else on it. |
| The data folder on iPhone     | **Untested.** The native app looks in Application Support under its bundle ID. Confirm on a device that Tauri uses the same folder.             |
| Locking while the app is open | Not built. The app asks for a password at launch only. The desktop app also locks when idle and on sleep.                                       |
| Managing profiles             | Not built. Creating, renaming, deleting and changing a password need the desktop app, so they must exist before it is retired.                  |
| Updates on the Mac            | Not built. The app has to check for an update, verify it with the existing key, replace itself and relaunch.                                    |
| The last Tauri update         | **Untested.** Check that Tauri's updater installs a native `.app` as an ordinary update.                                                        |
| Older macOS and iOS versions  | See below                                                                                                                                       |
| Permissions on iPhone         | Not done. Pairing by QR code needs the camera text, and sign-in links need the associated domains. Both are in the Tauri app and can be copied. |

**Older systems.** The native app needs iOS 26 and macOS 26. The Tauri app
supports iOS 16 and macOS 12.

- On iPhone, the App Store can keep offering older phones the last version that
  supports them. They stop getting updates.
- On the Mac, the update address contains the platform, processor and app
  version, but not the macOS version. As it stands, someone on macOS 15 could be
  sent an app that can't open. Fix this before the first native release, for
  example by having the last Tauri version send its macOS version, and keep
  serving the Tauri app to older Macs.

**Going back.** Once the native app has migrated a database, an older Tauri
version may not open it. Going back means restoring the backup made before the
migration.

Test the switch with data folders created by the released Tauri app: one plain
profile, several profiles, an encrypted profile and a locked one. Use invented
data.

## Features

The last two rows are a proposal.

| State            | Features                                                                                                                                                                                                                        |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Built            | Onboarding, dashboard, net worth, holdings, accounts, common activity types, performance, basic settings, add-ons, opening and unlocking profiles                                                                               |
| Needed to switch | Transfers and splits, imports, goals, device sync, Connect, income, spending, assistant, alternative assets, market data settings, health page, backups and exports, profile management, locking, and the MCP server on the Mac |
| To decide        | Allocation targets, theme choice, bulk editing on the phone                                                                                                                                                                     |

When a web pull request changes a feature in the "Built" row, it should either
change the native app too or open an issue for it.

## Order of work

1. Decide the oldest supported system, and bring this branch up to date with
   `main`.
2. Test the two untested links to existing data: keychain access and the iPhone
   data folder. If either fails, the plan changes.
3. Add the macOS job and move to Swift 6.
4. Generate the tokens, add previews to the components, and extend the ratchet.
5. Split the refresh counter and add `Route`.
6. Finish Activities as the model screen: every type, the form, saving, errors,
   refreshes, accessibility and tests. Later screens copy it.
7. Extract the shared startup code.
8. Add the remaining features, one pull request per area.
9. Build updates and test the switch from Tauri.

## Open questions

- **Oldest supported system.** iOS 26 and macOS 26 today. Going lower means
  replacing the Liquid Glass parts and other recent APIs with fallbacks.
- **Themes.** The web has eight. Recommended: Signature only at first, in light
  and dark, without changing the stored choice.
- **Features that stay off the phone.** See "To decide" above.
- **Widgets and Siri.** A widget can't read the app's own folder on iPhone. It
  needs a shared App Group folder, holding either the database or a small
  summary the app writes. Leave both out until after the switch.

## Architecture impact

This document changes no code. Of the proposals above, three cross a boundary in
`AGENTS.md` and need their own pull request and note:

- the shared startup builder, which changes how Tauri and the server start
- Mac updates, which add a network request to the native app
- serving different Mac updates by macOS version, which changes the update
  service
