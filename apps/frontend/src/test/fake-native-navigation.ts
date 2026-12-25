import type {
  NativePull,
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
  NativeTabBarHandlers,
} from "@/adapters";
import { act } from "@testing-library/react";

const initialState = {
  /** The tab bar's last configuration; null if it was never set up. */
  bar: null as NativeTabBarConfig | null,
  isBarHidden: false,
  selectedId: null as string | null,
  /** The sheet on screen, with its current rows. */
  sheet: null as NativeSheetConfig | null,
  /** How many sheets were presented. */
  presentations: 0,
  // Set to have the native side refuse.
  isBarBroken: false,
  isSheetBroken: false,
  isUpdateBroken: false,
  /** The bar is not set up until this resolves. */
  barGate: Promise.resolve(),
  /** The bar hides and shows, but doesn't say so until this resolves. */
  hidingGate: Promise.resolve(),
  /** Sheets are not presented until this resolves. */
  presentationGate: Promise.resolve(),
  /** Sheet updates are shown, but not acknowledged until this resolves. */
  updateGate: Promise.resolve(),
  /** The last touch handed over for pull to refresh. */
  pull: null as NativePull | null,
  isSpinning: false,
  // Set to have the native side not follow touches: false for no scroll view there.
  canFollowPull: true,
  isPullBroken: false,
};

let barHandlers: NativeTabBarHandlers | null = null;
let sheetHandlers: NativeSheetHandlers | null = null;
let refreshHandler: (() => void) | null = null;

/** What the iOS app's native bar, sheets and spinner would show, and the user's touches. */
export const nativeNavigation = {
  ...initialState,

  reset() {
    Object.assign(nativeNavigation, initialState);
    barHandlers = null;
    sheetHandlers = null;
    refreshHandler = null;
  },
  tapTab: (id: string) => act(() => barHandlers?.onSelected(id)),
  resizeBar: (height: number) => act(() => barHandlers?.onHeightChanged(height)),
  /** The sheet closes by itself after a row's tap. */
  tapRow(id: string) {
    act(() => sheetHandlers?.onRowSelected(id));
    nativeNavigation.dismissSheet();
  },
  search: (text: string) => act(() => sheetHandlers?.onSearchChanged(text)),
  dismissSheet() {
    nativeNavigation.sheet = null;
    act(() => sheetHandlers?.onDismissed());
  },
  /** The touch that the native side follows ends as a pull to refresh. */
  releasePull() {
    nativeNavigation.isSpinning = true;
    act(() => refreshHandler?.());
  },
  rowIds: () =>
    nativeNavigation.sheet?.content.sections.flatMap(({ rows }) => rows.map(({ id }) => id)),
};

/** The native navigation functions of `@/adapters`, for `vi.mock`. */
export const fakeNativeNavigationAdapter = {
  async setNativeTabBar(config: NativeTabBarConfig, handlers: NativeTabBarHandlers) {
    await nativeNavigation.barGate;
    if (nativeNavigation.isBarBroken) throw new Error("No tab bar");
    nativeNavigation.bar = config;
    barHandlers = handlers;
    nativeNavigation.selectedId = config.selectedId;
    return { height: 83 };
  },
  selectNativeTab(id: string | null) {
    if (nativeNavigation.isBarBroken) return Promise.reject(new Error("No tab bar"));
    nativeNavigation.selectedId = id;
    return Promise.resolve();
  },
  setNativeTabBarHidden(hidden: boolean) {
    nativeNavigation.isBarHidden = hidden;
    return nativeNavigation.hidingGate;
  },
  async presentNativeSheet(config: NativeSheetConfig, handlers: NativeSheetHandlers) {
    await nativeNavigation.presentationGate;
    if (nativeNavigation.isSheetBroken) throw new Error("No sheet");
    nativeNavigation.sheet = config;
    sheetHandlers = handlers;
    nativeNavigation.presentations += 1;
  },
  updateNativeSheet(sheetId: string, content: NativeSheetContent) {
    if (nativeNavigation.isUpdateBroken) return Promise.reject(new Error("No update"));
    const { sheet } = nativeNavigation;
    if (sheet?.sheetId === sheetId) nativeNavigation.sheet = { ...sheet, content };
    return nativeNavigation.updateGate;
  },
  dismissNativeSheet(sheetId: string) {
    if (nativeNavigation.sheet?.sheetId === sheetId) nativeNavigation.sheet = null;
    return Promise.resolve();
  },
  followNativePull(pull: NativePull, onRefresh: () => void) {
    nativeNavigation.pull = pull;
    if (nativeNavigation.isPullBroken) return Promise.reject(new Error("No pull"));
    refreshHandler = onRefresh;
    return Promise.resolve({ isFollowed: nativeNavigation.canFollowPull });
  },
  finishNativeRefresh() {
    nativeNavigation.isSpinning = false;
    return Promise.resolve();
  },
};

/** jsdom has no canvas: an icon is "drawn" as its svg's `data-icon`. */
export const fakeDrawIcon = {
  drawIcon: (element: Element) =>
    Promise.resolve(`icon:${element.querySelector("svg")?.getAttribute("data-icon")}`),
  drawAvatar: (element: Element) =>
    Promise.resolve(`avatar:${element.querySelector("svg")?.getAttribute("data-icon")}`),
  toHexColor: () => "#1c1917ff",
};
