import { finishNativeRefresh, followNativePull } from "@/adapters";
import { useRef, useState, type TouchEvent } from "react";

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

const warn = (error: unknown) => console.warn("Native pull to refresh:", error);

/**
 * The iOS app's pull to refresh. Each touch that goes down on a page at its top is handed
 * to the native side, which follows it, shows the spinner and says when to refresh. If it
 * can't, such as on a page too short to scroll, that touch is the web pull's.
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

  const refresh = () => {
    setIsRefreshing(true);
    onRefresh()
      .catch((error: unknown) => console.error("Pull to refresh failed:", error))
      .finally(() => {
        setIsRefreshing(false);
        finishNativeRefresh().catch(warn);
      });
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
      followNativePull({ x, y, top: pullTop(target, page), dark, label }, refresh)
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

  return { isRefreshing, handlers };
}

/** Whether nothing from `target` up to the page is scrolled down. */
function isAtTop(target: Element, page: Element) {
  for (let element: Element | null = target; element; element = element.parentElement) {
    if (element.scrollTop > 0) return false;
    if (element === page) break;
  }
  return true;
}

/**
 * Where the space that a pull opens starts: at the top of what scrolls. A header that
 * floats over that, as on the dashboard, stays in place, and the scroller inherits its
 * height. Other headers are in the scroller, and move with it.
 */
function pullTop(target: Element, page: Element) {
  // The outermost one, as smaller ones in a page don't refresh it.
  let scroller = page;
  for (let element = target; element !== page; element = element.parentElement!) {
    if (element.scrollHeight <= element.clientHeight) continue;
    if (/auto|scroll/.test(getComputedStyle(element).overflowY)) scroller = element;
  }
  if (page.scrollHeight > page.clientHeight) scroller = page;
  const headerHeight = getComputedStyle(scroller).getPropertyValue("--page-header-height");
  return scroller.getBoundingClientRect().top + (parseFloat(headerHeight) || 0);
}
