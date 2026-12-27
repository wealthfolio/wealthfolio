import { useEffect, useRef, type MouseEvent, type PointerEvent } from "react";

import { useHapticFeedback } from "./use-haptic-feedback";

const HOLD_MS = 450;
/** Travel (px) that makes the touch a swipe or a scroll instead. */
const MOVE_TOLERANCE = 10;

/**
 * Handlers that call `onLongPress` when a finger rests on an element, or on a
 * right-click. The tap the finger ends with is dropped, so a held row does not
 * also open. Without a handler the element behaves as if it had no long press.
 */
export function useLongPress(onLongPress: (() => void) | undefined) {
  const { triggerHaptic } = useHapticFeedback();
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const start = useRef({ x: 0, y: 0 });
  const fired = useRef(false);

  useEffect(() => () => clearTimeout(timer.current), []);

  const cancel = () => clearTimeout(timer.current);
  const fire = () => {
    cancel();
    if (fired.current) return;
    fired.current = true;
    triggerHaptic();
    onLongPress?.();
  };
  // A menu opened from the element renders outside it but bubbles here through React.
  const isInside = (e: MouseEvent<HTMLElement>) => e.currentTarget.contains(e.target as Node);

  return {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      cancel();
      fired.current = false;
      if (!onLongPress || e.pointerType === "mouse" || !e.isPrimary || !isInside(e)) return;
      start.current = { x: e.clientX, y: e.clientY };
      timer.current = setTimeout(fire, HOLD_MS);
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      const { x, y } = start.current;
      if (Math.hypot(e.clientX - x, e.clientY - y) > MOVE_TOLERANCE) cancel();
    },
    onPointerUp: cancel,
    // The browser took the touch over to scroll.
    onPointerCancel: cancel,
    // Android's own long press, and a right-click.
    onContextMenu: (e: MouseEvent<HTMLElement>) => {
      if (!isInside(e)) return;
      e.preventDefault();
      if (onLongPress) fire();
    },
    onClickCapture: (e: MouseEvent<HTMLElement>) => {
      if (!fired.current || !isInside(e)) return;
      fired.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  };
}
