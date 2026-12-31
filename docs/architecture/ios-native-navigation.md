# iOS native navigation

In the iOS app, four pieces of the phone layout are UIKit views over the web
view instead of web elements:

| Piece           | Native view                 | Web equivalent                          |
| --------------- | --------------------------- | --------------------------------------- |
| Navigation bar  | `UITabBar`                  | The glass bar in `mobile-navbar.tsx`    |
| More menu       | A system sheet with a list  | The bottom sheet in `mobile-navbar.tsx` |
| Quick launch    | The same, with a search bar | The bottom sheet in `app-launcher.tsx`  |
| Pull to refresh | A spinner over the page     | `use-pull-to-refresh.ts`                |

Everything else is the web app: pages, routing, the data, and the profile page
that the More menu opens. Android, the desktop app, and browsers (including
Safari on an iPhone) don't use any of this.

## Who does what

React keeps all the state. It decides what the rows are, filters them, and
handles taps with React Router. The native side draws what it is sent and
reports what the user did; it stores nothing and reads no data of its own.

```
mobile-navbar.tsx, app-launcher.tsx, mobile-navigation-container.tsx
                 │
NativeTabBar, NativeListSheet, useNativePullToRefresh
                 │                    apps/frontend/src/pages/layouts/navigation/native/
adapters/tauri/native-navigation.ts   commands ↓   events ↑
                 │
NativeNavigationPlugin.swift          apps/tauri/plugins/native-navigation/
```

`NativeTabBar` and `NativeListSheet` are declarative: the native view is on
screen while the component is mounted, follows its props, and goes away when it
unmounts.

| Command              | Events                                                     |
| -------------------- | ---------------------------------------------------------- |
| `listen`             | Opens the channel for all of them                          |
| `set_tab_bar`        | `tabSelected`, `tabBarHeightChanged`                       |
| `select_tab`         |                                                            |
| `set_tab_bar_hidden` |                                                            |
| `present_sheet`      | `sheetRowSelected`, `sheetSearchChanged`, `sheetDismissed` |
| `update_sheet`       |                                                            |
| `dismiss_sheet`      |                                                            |
| `follow_pull`        | `refreshRequested`                                         |
| `finish_refresh`     |                                                            |

Events come back through one Tauri `Channel` per page, which the adapter opens
before the first command that needs it. There is only one because Tauri keeps
every channel it is sent until the app quits. Its plugin listeners
(`addPluginListener`) aren't used: they are added and removed on another queue
than UIKit's events, on the same unguarded dictionary.

A command has to be in four places: the adapter, the Swift plugin, `COMMANDS` in
`build.rs`, and `permissions/default.toml`.
`adapters/tauri/native-navigation.test.ts` compares them, and the events. The
types in `adapters/types.ts` and `CommandArguments.swift` are kept in step by
hand.

## Behaviour to know about

- **Fallback.** If a command fails, the web version shows instead. The bar stays
  a web one until the page reloads; the sheets are tried again at each opening,
  and pull to refresh at each touch.
- **Nothing in the page can cover the bar**, and a tap on it isn't a tap outside
  a popup, which would close it. So while a dialog, menu or other popup is open,
  the native bar is hidden and the web one is there instead, under the popup. A
  popup wrongly taken for open then costs the native look, not the navigation:
  don't hide the native bar without showing the web one. Popups of a screen kept
  out of sight don't count. `use-is-popup-open.ts` finds them by their
  `data-slot`: a new kind of popup in `@wealthfolio/ui` has to be added there.
  Popups inside an add-on's frame can't be detected.
- **The keyboard** covers the bar by itself, as in any iOS app.
- **Clearance.** The bar reports its height, and `app-layout.tsx` sets
  `--mobile-nav-total-offset` to it. Use that variable, as for the web bar.
  Outside the app shell, as the toasts are, there is `--native-tab-bar-height`.
- **Page reloads.** Locking the app and switching profiles reload the page
  without unmounting React. The plugin watches the web view and clears the bar,
  any open sheet and the refresh spinner when a load starts.
- **The idle lock** only sees touches in the page. The adapter reports those in
  the native views through `nativeTouches`.
- **Icons and colours** come from the page. The components render their icons
  hidden, `draw-icon.ts` draws them as images, and the native side tints them
  with the theme's colours. The dot on Connect is a `badge`, drawn natively.
- **Fonts.** The sheets follow the app's font setting in style only: they use
  the system's sans, serif or monospaced font, not the web app's font files.
  Arabic is always sans, as on the pages.
- **Languages.** All text is sent translated, with the app's direction and text
  size, which can differ from the phone's. Nothing is localized in Swift.
- **VoiceOver** reads the same labels as in the web versions.
- **Before iOS 26** the bar is the older full-width one, without a pill: the
  selected tab stands out because the others are dimmed.

## Pull to refresh

The web app hands over each touch that goes down on a page at its top, with
`follow_pull`. The plugin finds the page's scroll view under the finger and
watches its pan until the finger lifts: far enough down, and mostly straight
down, it refreshes. React runs the refresh and then calls `finish_refresh`.

- **WebKit's scroll views are only read.** A `UIRefreshControl` would seem the
  obvious choice, but it holds the page down with the scroll view's inset, and
  WebKit resets both the inset and the position when the page's content changes.
  A refresh does just that, so the page jumped back and took the spinner along.
- **The web app holds the page down** during the refresh, with an animation of
  the scroller's `translate`, which WebKit leaves alone. The spinner has no
  background, so it must not be over content: once the page is scrolled, the
  phone turned, a popup opened or another page shown, it goes and the page moves
  back up, though the refresh goes on.
- **The scroll view is found again for each touch**, as WebKit replaces them
  when pages come, go and change.
- **A touch that can't be followed is the web pull's.** That is so on a page too
  short to scroll, which has no scroll view of its own, and would be if WebKit
  changed how it builds them.
- **Not for** touches in popups, which reach the page only through React's tree,
  and not in Settings, which have nothing to refresh.

## Changing it

- The sources target iOS 16, the app's minimum. `build.rs` sets it, since the
  Tauri CLI and `cargo check` ask for an older one.
- The crate is empty on other platforms, but Cargo still needs its manifest
  there: the `Dockerfile` copies `apps/tauri/plugins` for that reason.
- `cargo check --locked -p wealthfolio-app --target aarch64-apple-ios-sim`
  compiles the Swift sources.
- The tests replace the native side with `src/test/fake-native-navigation.ts`.
  They can't see the native views: check layout, dark mode, a right-to-left
  language and VoiceOver on a simulator or a phone. Rotate it too, also after
  using the keyboard: UIKit's surprises are mostly there.
