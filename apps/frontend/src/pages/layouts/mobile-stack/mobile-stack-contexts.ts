import { createContext } from "react";
import type { StackConfig, StackState } from "./stack-model";

/** Which of the stack's ways off a guarded screen was taken: Android's Back, or tapping its tab again. */
export type LeaveAttempt = "back" | "tab";

export interface MobileStackContextValue {
  state: StackState;
  config: StackConfig;
  /** Returns to the screen under the top one, or goes back in history at a tab's root. */
  back: () => void;
  /** Shows a tab as it was left; on the tab already shown, returns it to its first screen. */
  openTab: (tabId: string) => void;
  /**
   * The last navigation was a history step the app did not make: the browser's
   * back or forward, Safari's own back swipe, or Android's default Back.
   */
  historyDriven: boolean;
  /**
   * Whether the browser played its own transition for the last history step
   * (`PopStateEvent.hasUAVisualTransition`); null where browsers don't say.
   */
  popAnimated: boolean | null;
  /**
   * Holds the stack's own ways off a screen with unsaved work (Android's Back,
   * tapping its tab again; the edge swipe is off): `onAttempt` runs instead, for
   * the page to ask, with the leave to make if the user agrees and which way was
   * taken. Returns the release, which also runs while the screen is hidden.
   */
  guardScreen: (
    screenId: string,
    onAttempt: (proceed: () => void, via: LeaveAttempt) => void,
  ) => () => void;
  /** Screens whose system backs are held. */
  guardedScreens: ReadonlySet<string>;
  /**
   * Marks a screen as holding unsaved work, or no longer. Unlike a guard it
   * outlasts the screen being hidden, which tears its effects down, so the
   * stack can keep that screen and its tab mounted.
   */
  markUnsaved: (screenId: string, unsaved: boolean) => void;
  /** Screens holding unsaved work, shown or hidden: never unmounted to save memory. */
  unsavedScreens: ReadonlySet<string>;
}

export const MobileStackContext = createContext<MobileStackContextValue | null>(null);

/** Id of the stacked screen a page is rendered in. */
export const StackScreenContext = createContext<string | null>(null);
