// The iOS app's UIKit tab bar and list sheets (apps/tauri/plugins/native-navigation).
// See docs/architecture/ios-native-navigation.md.
import { Channel, invoke } from "@tauri-apps/api/core";

import type {
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  NativeTabBarHandlers,
} from "../types";

type TabBarEvent = { type: "selected"; id: string } | { type: "heightChanged"; height: number };

type SheetEvent =
  | { type: "rowSelected"; id: string }
  | { type: "searchChanged"; text: string }
  | { type: "dismissed" };

/**
 * Shows the tab bar with these tabs. Resolves with its height in CSS pixels. The
 * handlers replace those of an earlier call.
 */
export const setNativeTabBar = (
  config: NativeTabBarConfig,
  handlers: NativeTabBarHandlers,
): Promise<{ height: number }> => {
  // A channel counts its messages from each call it is sent with, so it can't be reused.
  const onEvent = new Channel<TabBarEvent>((event) => {
    if (event.type === "selected") handlers.onSelected(event.id);
    else handlers.onHeightChanged(event.height);
  });
  return invoke("plugin:native-navigation|set_tab_bar", { ...config, onEvent });
};

/** Marks the current route's tab, or none. */
export const selectNativeTab = (id: string | null): Promise<void> =>
  invoke("plugin:native-navigation|select_tab", { id });

export const setNativeTabBarHidden = (hidden: boolean): Promise<void> =>
  invoke("plugin:native-navigation|set_tab_bar_hidden", { hidden });

/** Rejects if the sheet can't be presented, for the caller to show a web one. */
export const presentNativeSheet = (
  config: NativeSheetConfig,
  handlers: NativeSheetHandlers,
): Promise<void> => {
  const onEvent = new Channel<SheetEvent>((event) => {
    if (event.type === "rowSelected") handlers.onRowSelected(event.id);
    else if (event.type === "searchChanged") handlers.onSearchChanged(event.text);
    else handlers.onDismissed();
  });
  return invoke("plugin:native-navigation|present_sheet", { ...config, onEvent });
};

/** Replaces the rows of a sheet, if it is still shown. */
export const updateNativeSheet = (sheetId: string, content: NativeSheetContent): Promise<void> =>
  invoke("plugin:native-navigation|update_sheet", { sheetId, content });

/** Closes a sheet, if it is still shown. */
export const dismissNativeSheet = (sheetId: string): Promise<void> =>
  invoke("plugin:native-navigation|dismiss_sheet", { sheetId });
