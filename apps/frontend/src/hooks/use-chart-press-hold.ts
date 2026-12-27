import { useEffect } from "react";

/** How long a finger rests on a chart before it scrubs. */
const HOLD_MS = 300;
/** Travel (px) that makes the touch a swipe or a scroll instead. */
const MOVE_TOLERANCE = 10;

let held = false;

/** Whether a finger is scrubbing a chart, so the page must not follow it. */
export const isChartHeld = () => held;

/**
 * On touch screens, a chart's tooltip waits for a press and hold, then follows the
 * finger until it lifts. Any other drag over a chart swipes or scrolls the page.
 *
 * Recharts shows its tooltip on the first touchmove and has no setting for this. One
 * set of listeners, ahead of React's, covers every chart in the app.
 */
export function useChartPressHold() {
  useEffect(() => {
    let chart: Element | null = null;
    let touch: Touch;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const hold = () => {
      if (!chart) return;
      held = true;
      // Page swipes and pull to refresh are watching this touch too: end it for them.
      chart.parentElement?.dispatchEvent(new Event("touchcancel", { bubbles: true }));
      // Shows the tooltip before the finger moves.
      chart.dispatchEvent(
        new TouchEvent("touchmove", { bubbles: true, cancelable: true, touches: [touch] }),
      );
    };

    const release = () => {
      clearTimeout(timer);
      const scrubbed = held ? chart : null;
      held = false;
      chart = null;
      // Recharts keeps the tooltip open after a touch. It also handles moves a frame
      // late, so this waits for the last one.
      if (scrubbed) {
        requestAnimationFrame(() =>
          scrubbed.dispatchEvent(
            new MouseEvent("mouseout", { bubbles: true, relatedTarget: scrubbed.parentElement }),
          ),
        );
      }
    };

    const onTouchStart = (event: TouchEvent) => {
      release();
      const target = event.target instanceof Element ? event.target : null;
      const touched = target?.closest(".recharts-wrapper");
      if (!touched?.querySelector(".recharts-tooltip-wrapper")) return;
      chart = touched;
      touch = event.touches[0];
      if (event.touches.length === 1) timer = setTimeout(hold, HOLD_MS);
    };

    const onTouchMove = (event: TouchEvent) => {
      if (!chart) return;
      if (held) {
        // Keeps the page from scrolling under the finger.
        event.preventDefault();
        return;
      }
      const { clientX, clientY } = event.touches[0];
      if (Math.hypot(clientX - touch.clientX, clientY - touch.clientY) > MOVE_TOLERANCE) {
        clearTimeout(timer);
      }
      // React delivers the event from its target up. Starting at the chart's parent
      // skips the chart only; stopping the event would stop the page swipe as well.
      Object.defineProperty(event, "target", { value: chart.parentElement });
    };

    const onTouchCancel = (event: TouchEvent) => {
      // Not the one `hold` sends.
      if (event.isTrusted) release();
    };

    const onContextMenu = (event: Event) => {
      if (held) event.preventDefault();
    };

    const capture = { capture: true, passive: true };
    const blocking = { capture: true, passive: false };
    window.addEventListener("touchstart", onTouchStart, capture);
    window.addEventListener("touchmove", onTouchMove, blocking);
    window.addEventListener("touchend", release, capture);
    window.addEventListener("touchcancel", onTouchCancel, capture);
    window.addEventListener("contextmenu", onContextMenu, blocking);
    return () => {
      release();
      window.removeEventListener("touchstart", onTouchStart, capture);
      window.removeEventListener("touchmove", onTouchMove, blocking);
      window.removeEventListener("touchend", release, capture);
      window.removeEventListener("touchcancel", onTouchCancel, capture);
      window.removeEventListener("contextmenu", onContextMenu, blocking);
    };
  }, []);
}
