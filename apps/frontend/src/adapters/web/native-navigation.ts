// Native navigation exists only in the iOS app; a browser always shows the web bar and
// sheets.
import type {
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  UnlistenFn,
} from "../types";

const unsupported = () =>
  Promise.reject(new Error("Native navigation is only available in the iOS app"));

export const setNativeTabBar = (_config: NativeTabBarConfig): Promise<{ height: number }> =>
  unsupported();
export const selectNativeTab = (_id: string | null): Promise<void> => unsupported();
export const setNativeTabBarHidden = (_hidden: boolean): Promise<void> => unsupported();
export const listenNativeTabSelected = (_handler: (id: string) => void): Promise<UnlistenFn> =>
  unsupported();
export const listenNativeTabBarHeight = (_handler: (height: number) => void): Promise<UnlistenFn> =>
  unsupported();
export const presentNativeSheet = (_config: NativeSheetConfig): Promise<void> => unsupported();
export const updateNativeSheet = (_sheetId: string, _content: NativeSheetContent): Promise<void> =>
  unsupported();
export const dismissNativeSheet = (_sheetId: string): Promise<void> => unsupported();
export const listenNativeSheet = (
  _sheetId: string,
  _handlers: NativeSheetHandlers,
): Promise<UnlistenFn> => unsupported();
