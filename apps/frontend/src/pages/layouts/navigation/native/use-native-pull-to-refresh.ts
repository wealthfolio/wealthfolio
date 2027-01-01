import { finishNativeRefresh, followNativePull } from "@/adapters";
import { isHapticFeedbackOff } from "@/hooks/use-haptic-feedback";
import { useCallback, useEffect, useRef, useState, type TouchEvent } from "react";

type TouchHandler = (event: TouchEvent<HTMLElement>) => void;

export interface PullHandlers {
  onTouchStart: TouchHandler;
  onTouchMove: TouchHandler;
  onTouchEnd: TouchHandler;
  onTouchCancel: TouchHandler;
}

interface UseNativePullToRefreshOptions {
  /** The web pull to refresh, for the touches that the native side can't follow. */
  webHandlers: PullHandlers;
  /** Whether a pull does anything now. */
  isEnabled: boolean;
  /** Read by VoiceOver when the refresh starts. */
  label: string;
  onRefresh: () => Promise<void>;
}

/** The space for the spinner above the page during a refresh, as tall as iOS makes it. */
const GAP_HEIGHT = 60;
/** A refresh can take no time: the page must not close the gap while it still opens. */
const MINIMUM_DURATION = 800;

const warn = (error: unknown) => console.warn("Native pull to refresh:", error);

/**
 * The iOS app's pull to refresh. Each touch that goes down on a page at its top is handed
 * to the native side, which follows it, shows the spinner and says when to refresh; the page
 * stays down, clear of the spinner, until that is done. If the native side can't follow a
 * touch, such as on a page too short to scroll, that touch is the web pull's.
 */
export function useNativePullToRefresh({
  webHandlers,
  isEnabled,
  label,
  onRefresh,
}: UseNativePullToRefreshOptions) {
  const [isRefreshing, setIsRefreshing] = useState(false);
  // The touch the web pull follows, if any; a new object for each touch.
  const touchRef = useRef({ isWebs: false });

  // Lets the page back up, while it is held down for a refresh.
  const closeGapRef = useRef<(() => void) | null>(null);

  /** Takes the spinner away and lets the page back up. The refresh itself goes on. */
  const hideSpinner = useCallback(() => {
    closeGapRef.current?.();
    closeGapRef.current = null;
    finishNativeRefresh().catch(warn);
  }, []);

  // The spinner is over the web view, so it would outlive the page.
  useEffect(
    () => () => {
      if (closeGapRef.current) hideSpinner();
    },
    [hideSpinner],
  );

  const refresh = async (scroller: Element, bottomBars: BottomBar[]) => {
    setIsRefreshing(true);
    closeGapRef.current = openGap(scroller, bottomBars, hideSpinner);
    await Promise.all([
      onRefresh().catch((error: unknown) => console.error("Pull to refresh failed:", error)),
      new Promise((resolve) => setTimeout(resolve, MINIMUM_DURATION)),
    ]);
    setIsRefreshing(false);
    hideSpinner();
  };

  const handlers: PullHandlers = {
    onTouchStart(event) {
      const touch = { isWebs: false };
      touchRef.current = touch;
      const page = event.currentTarget;
      const { target } = event;
      // Touches in a page's popups get here through React's tree, but are not the page's.
      if (!(target instanceof Element) || !page.contains(target)) return;
      if (!isEnabled || isRefreshing || event.touches.length > 1 || !isAtTop(target, page)) return;

      webHandlers.onTouchStart(event);
      const { clientX: x, clientY: y } = event.touches[0];
      const dark = document.documentElement.classList.contains("dark");
      const scroller = pageScroller(target, page);
      const top = pullTop(scroller);
      // Measured now, as the page is out of place when it is let go.
      const bottomBars = findBottomBars(scroller);
      const vibrates = !isHapticFeedbackOff();
      followNativePull(
        { x, y, top, dark, label, vibrates },
        () => void refresh(scroller, bottomBars),
      )
        .catch((error: unknown) => {
          warn(error);
          return { isFollowed: false };
        })
        .then(({ isFollowed }) => {
          touch.isWebs = !isFollowed;
        });
    },
    onTouchMove(event) {
      if (touchRef.current.isWebs) webHandlers.onTouchMove(event);
    },
    onTouchEnd: webHandlers.onTouchEnd,
    onTouchCancel: webHandlers.onTouchCancel,
  };

  return { isRefreshing, hideSpinner, handlers };
}

/** Whether nothing from `target` up to the page is scrolled down. */
function isAtTop(target: Element, page: Element) {
  for (let element: Element | null = target; element; element = element.parentElement) {
    if (element.scrollTop > 0) return false;
    if (element === page) break;
  }
  return true;
}

/** The outermost element around `target` that scrolls; smaller ones don't refresh the page. */
function pageScroller(target: Element, page: Element) {
  if (page.scrollHeight > page.clientHeight) return page;
  let scroller = page;
  for (let element = target; element !== page; element = element.parentElement!) {
    if (element.scrollHeight <= element.clientHeight) continue;
    if (/auto|scroll/.test(getComputedStyle(element).overflowY)) scroller = element;
  }
  return scroller;
}

/**
 * Where the space that a pull opens starts: at the top of what scrolls. A header that
 * floats over that, as on the dashboard, stays in place, and the scroller inherits its
 * height. Other headers are in the scroller, and move with it.
 */
function pullTop(scroller: Element) {
  const headerHeight = getComputedStyle(scroller).getPropertyValue("--page-header-height");
  return scroller.getBoundingClientRect().top + (parseFloat(headerHeight) || 0);
}

interface BottomBar {
  element: Element;
  /** How far it has to move within the page, which moves down by the gap. */
  move: number;
}

/** The bars that stick to the bottom of the page and have less room below than the gap. */
function findBottomBars(scroller: Element): BottomBar[] {
  const { bottom } = scroller.getBoundingClientRect();
  return [...scroller.querySelectorAll(".sticky")].flatMap((element) => {
    // NaN for a bar that sticks to the top.
    const lowest = bottom - parseFloat(getComputedStyle(element).bottom);
    const room = Math.max(0, lowest - element.getBoundingClientRect().bottom);
    return room < GAP_HEIGHT ? [{ element, move: room - GAP_HEIGHT }] : [];
  });
}

/**
 * Moves the page down while it bounces back from the pull, so that it comes to rest below
 * the spinner. The scroll position can't do that: WebKit resets it when the content changes.
 * Bars at its bottom move less, or they would go under the tab bar.
 *
 * Calls `onMoved` once the page no longer rests there: it is scrolled, or the phone turned.
 * Returns what lets the page back up.
 */
function openGap(scroller: Element, bottomBars: BottomBar[], onMoved: () => void) {
  const animations = [{ element: scroller, move: GAP_HEIGHT }, ...bottomBars].map(
    ({ element, move }) =>
      element.animate(
        { translate: ["0 0", `0 ${move}px`] },
        // As fast as the bounce, or the page would rise too far and come down again.
        { duration: 600, easing: "cubic-bezier(0.2, 0.7, 0.3, 1)", fill: "forwards" },
      ),
  );

  const listeners = new AbortController();
  const { signal } = listeners;
  scroller.addEventListener("scroll", () => scroller.scrollTop > 1 && onMoved(), { signal });
  window.addEventListener("resize", onMoved, { signal });

  return () => {
    listeners.abort();
    for (const animation of animations) {
      animation.effect?.updateTiming({ duration: 300, easing: "ease-in-out" });
      animation.reverse();
    }
  };
}
