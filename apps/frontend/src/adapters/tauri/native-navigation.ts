// The iOS app's UIKit tab bar, list sheets and pull to refresh (apps/tauri/plugins/native-navigation).
// See docs/architecture/ios-native-navigation.md.
import { Channel, invoke } from "@tauri-apps/api/core";

import type {
  NativePull,
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  NativeTabBarHandlers,
} from "../types";

type NativeEvent =
  | { type: "tabSelected"; id: string }
  | { type: "tabBarHeightChanged"; height: number }
  | { type: "sheetRowSelected"; sheetId: string; id: string }
  | { type: "sheetSearchChanged"; sheetId: string; text: string }
  | { type: "sheetDismissed"; sheetId: string }
  | { type: "refreshRequested" };

let tabBarHandlers: NativeTabBarHandlers | null = null;
const sheetHandlers = new Map<string, NativeSheetHandlers>();
let refreshHandler: (() => void) | null = null;

/** Has a "touch" event for what the user does in the native views, which the page doesn't see. */
export const nativeTouches = new EventTarget();

function handleEvent(event: NativeEvent) {
  if (event.type !== "tabBarHeightChanged") nativeTouches.dispatchEvent(new Event("touch"));
  switch (event.type) {
    case "tabSelected":
      tabBarHandlers?.onSelected(event.id);
      break;
    case "tabBarHeightChanged":
      tabBarHandlers?.onHeightChanged(event.height);
      break;
    case "sheetRowSelected":
      sheetHandlers.get(event.sheetId)?.onRowSelected(event.id);
      break;
    case "sheetSearchChanged":
      sheetHandlers.get(event.sheetId)?.onSearchChanged(event.text);
      break;
    case "sheetDismissed":
      sheetHandlers.get(event.sheetId)?.onDismissed();
      sheetHandlers.delete(event.sheetId);
      break;
    case "refreshRequested":
      refreshHandler?.();
      break;
  }
}

let listening: Promise<void> | null = null;

/** Opens the events' channel, once: Tauri never lets go of a channel that it was sent. */
function listen(): Promise<void> {
  listening ??= invoke<void>("plugin:native-navigation|listen", {
    onEvent: new Channel<NativeEvent>(handleEvent),
  }).catch((error: unknown) => {
    listening = null;
    throw error;
  });
  return listening;
}

/**
 * Shows the tab bar with these tabs. Resolves with its height in CSS pixels. The
 * handlers replace those of an earlier call.
 */
export const setNativeTabBar = async (
  config: NativeTabBarConfig,
  handlers: NativeTabBarHandlers,
): Promise<{ height: number }> => {
  tabBarHandlers = handlers;
  await listen();
  return invoke("plugin:native-navigation|set_tab_bar", { ...config });
};

/** Marks the current route's tab, or none. */
export const selectNativeTab = (id: string | null): Promise<void> =>
  invoke("plugin:native-navigation|select_tab", { id });

export const setNativeTabBarHidden = (hidden: boolean): Promise<void> =>
  invoke("plugin:native-navigation|set_tab_bar_hidden", { hidden });

/** Rejects if the sheet can't be presented, for the caller to show a web one. */
export const presentNativeSheet = async (
  config: NativeSheetConfig,
  handlers: NativeSheetHandlers,
): Promise<void> => {
  sheetHandlers.set(config.sheetId, handlers);
  try {
    await listen();
    await invoke("plugin:native-navigation|present_sheet", { ...config });
  } catch (error) {
    sheetHandlers.delete(config.sheetId);
    throw error;
  }
};

/** Replaces the rows of a sheet, if it is still shown. */
export const updateNativeSheet = (sheetId: string, content: NativeSheetContent): Promise<void> =>
  invoke("plugin:native-navigation|update_sheet", { sheetId, content });

/** Closes a sheet, if it is still shown. */
export const dismissNativeSheet = (sheetId: string): Promise<void> =>
  invoke("plugin:native-navigation|dismiss_sheet", { sheetId });

/**
 * Has the native side follow a touch that has just gone down on a page at its top, and
 * call `onRefresh` if it ends as a pull to refresh. Its spinner then shows until
 * `finishNativeRefresh`. Resolves with whether it follows the touch: if not, the caller
 * has to.
 */
export const followNativePull = async (
  pull: NativePull,
  onRefresh: () => void,
): Promise<{ isFollowed: boolean }> => {
  refreshHandler = onRefresh;
  await listen();
  return invoke("plugin:native-navigation|follow_pull", { ...pull });
};

export const finishNativeRefresh = (): Promise<void> =>
  invoke("plugin:native-navigation|finish_refresh");
