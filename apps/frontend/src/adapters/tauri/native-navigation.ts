// The iOS app's UIKit tab bar and list sheets (apps/tauri/plugins/native-navigation).
// See docs/architecture/ios-native-navigation.md.
import { addPluginListener, invoke } from "@tauri-apps/api/core";

import type {
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  UnlistenFn,
} from "../types";

async function listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  const listener = await addPluginListener<T>("native-navigation", event, handler);
  return () => listener.unregister();
}

/** Shows the tab bar with these tabs. Resolves with its height in CSS pixels. */
export const setNativeTabBar = (config: NativeTabBarConfig): Promise<{ height: number }> =>
  invoke("plugin:native-navigation|set_tab_bar", { ...config });

/** Marks the current route's tab, or none. */
export const selectNativeTab = (id: string | null): Promise<void> =>
  invoke("plugin:native-navigation|select_tab", { id });

export const setNativeTabBarHidden = (hidden: boolean): Promise<void> =>
  invoke("plugin:native-navigation|set_tab_bar_hidden", { hidden });

export const listenNativeTabSelected = (handler: (id: string) => void): Promise<UnlistenFn> =>
  listen<{ id: string }>("tabSelected", ({ id }) => handler(id));

/** The bar's height changed, for example on rotation. */
export const listenNativeTabBarHeight = (handler: (height: number) => void): Promise<UnlistenFn> =>
  listen<{ height: number }>("tabBarHeightChanged", ({ height }) => handler(height));

/** Rejects if the sheet can't be presented, for the caller to show a web one. */
export const presentNativeSheet = (config: NativeSheetConfig): Promise<void> =>
  invoke("plugin:native-navigation|present_sheet", { ...config });

/** Replaces the rows of a sheet, if it is still shown. */
export const updateNativeSheet = (sheetId: string, content: NativeSheetContent): Promise<void> =>
  invoke("plugin:native-navigation|update_sheet", { sheetId, content });

/** Closes a sheet, if it is still shown. */
export const dismissNativeSheet = (sheetId: string): Promise<void> =>
  invoke("plugin:native-navigation|dismiss_sheet", { sheetId });

/** Listens to one sheet's events. */
export const listenNativeSheet = async (
  sheetId: string,
  handlers: NativeSheetHandlers,
): Promise<UnlistenFn> => {
  const listenSheet = <T>(event: string, handler: (payload: T) => void) =>
    listen<T & { sheetId: string }>(event, (payload) => {
      if (payload.sheetId === sheetId) handler(payload);
    });
  const unlisteners = await Promise.all([
    listenSheet<{ id: string }>("sheetRowSelected", ({ id }) => handlers.onRowSelected(id)),
    listenSheet<{ text: string }>("sheetSearchChanged", ({ text }) =>
      handlers.onSearchChanged(text),
    ),
    listenSheet("sheetDismissed", () => handlers.onDismissed()),
  ]);
  return async () => {
    await Promise.all(unlisteners.map((unlisten) => unlisten()));
  };
};
