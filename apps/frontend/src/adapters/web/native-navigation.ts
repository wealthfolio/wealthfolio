// Native navigation exists only in the iOS app; a browser always has the web bar, sheets
// and pull to refresh.
import type {
  NativePull,
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  NativeTabBarHandlers,
} from "../types";

const unsupported = () =>
  Promise.reject(new Error("Native navigation is only available in the iOS app"));

export const setNativeTabBar = (
  _config: NativeTabBarConfig,
  _handlers: NativeTabBarHandlers,
): Promise<{ height: number }> => unsupported();
export const selectNativeTab = (_id: string | null): Promise<void> => unsupported();
export const setNativeTabBarHidden = (_hidden: boolean): Promise<void> => unsupported();
export const presentNativeSheet = (
  _config: NativeSheetConfig,
  _handlers: NativeSheetHandlers,
): Promise<void> => unsupported();
export const updateNativeSheet = (_sheetId: string, _content: NativeSheetContent): Promise<void> =>
  unsupported();
export const dismissNativeSheet = (_sheetId: string): Promise<void> => unsupported();
export const followNativePull = (
  _pull: NativePull,
  _onRefresh: () => void,
): Promise<{ isFollowed: boolean }> => unsupported();
export const finishNativeRefresh = (): Promise<void> => unsupported();
