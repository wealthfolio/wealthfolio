import type {
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeTabBarConfig,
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
};

let tabHandler: ((id: string) => void) | null = null;
let heightHandler: ((height: number) => void) | null = null;
const sheetHandlers = new Map<string, NativeSheetHandlers>();

const stopped = () => Promise.resolve();
const openSheetHandlers = () => sheetHandlers.get(nativeNavigation.sheet?.sheetId ?? "");

/** What the iOS app's native bar and sheets would show, and the user's taps on them. */
export const nativeNavigation = {
  ...initialState,

  reset() {
    Object.assign(nativeNavigation, initialState);
    tabHandler = null;
    heightHandler = null;
    sheetHandlers.clear();
  },
  isListeningToTabs: () => tabHandler !== null,
  tapTab: (id: string) => act(() => tabHandler?.(id)),
  resizeBar: (height: number) => act(() => heightHandler?.(height)),
  /** The sheet closes by itself after a row's tap. */
  tapRow(id: string) {
    const handlers = openSheetHandlers();
    act(() => handlers?.onRowSelected(id));
    nativeNavigation.dismissSheet();
  },
  search: (text: string) => act(() => openSheetHandlers()?.onSearchChanged(text)),
  dismissSheet() {
    const handlers = openSheetHandlers();
    nativeNavigation.sheet = null;
    act(() => handlers?.onDismissed());
  },
  rowIds: () =>
    nativeNavigation.sheet?.content.sections.flatMap(({ rows }) => rows.map(({ id }) => id)),
};

/** The native navigation functions of `@/adapters`, for `vi.mock`. */
export const fakeNativeNavigationAdapter = {
  setNativeTabBar(config: NativeTabBarConfig) {
    if (nativeNavigation.isBarBroken) return Promise.reject(new Error("No tab bar"));
    nativeNavigation.bar = config;
    nativeNavigation.selectedId = config.selectedId;
    return Promise.resolve({ height: 83 });
  },
  selectNativeTab(id: string | null) {
    nativeNavigation.selectedId = id;
    return Promise.resolve();
  },
  setNativeTabBarHidden(hidden: boolean) {
    nativeNavigation.isBarHidden = hidden;
    return Promise.resolve();
  },
  listenNativeTabSelected(handler: (id: string) => void) {
    tabHandler = handler;
    return Promise.resolve(() => {
      if (tabHandler === handler) tabHandler = null;
      return stopped();
    });
  },
  listenNativeTabBarHeight(handler: (height: number) => void) {
    heightHandler = handler;
    return Promise.resolve(stopped);
  },
  presentNativeSheet(config: NativeSheetConfig) {
    if (nativeNavigation.isSheetBroken) return Promise.reject(new Error("No sheet"));
    nativeNavigation.sheet = config;
    nativeNavigation.presentations += 1;
    return Promise.resolve();
  },
  updateNativeSheet(sheetId: string, content: NativeSheetContent) {
    const { sheet } = nativeNavigation;
    if (sheet?.sheetId === sheetId) nativeNavigation.sheet = { ...sheet, content };
    return Promise.resolve();
  },
  dismissNativeSheet(sheetId: string) {
    if (nativeNavigation.sheet?.sheetId === sheetId) nativeNavigation.sheet = null;
    return Promise.resolve();
  },
  listenNativeSheet(sheetId: string, handlers: NativeSheetHandlers) {
    sheetHandlers.set(sheetId, handlers);
    return Promise.resolve(() => {
      sheetHandlers.delete(sheetId);
      return stopped();
    });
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
