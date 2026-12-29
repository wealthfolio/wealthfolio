import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { useLongPress } from "./use-long-press";

vi.mock("./use-haptic-feedback", () => ({
  useHapticFeedback: () => ({ triggerHaptic: vi.fn() }),
}));

function Row({ onTap, onHold }: { onTap: () => void; onHold?: () => void }) {
  return (
    <button {...useLongPress(onHold)} onClick={onTap}>
      Row
    </button>
  );
}

const tapFor = (ms: number) => {
  const row = screen.getByRole("button");
  fireEvent.pointerDown(row, { pointerType: "touch", isPrimary: true });
  act(() => vi.advanceTimersByTime(ms));
  fireEvent.pointerUp(row);
  fireEvent.click(row);
};

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

it("holds instead of tapping when the finger rests", () => {
  const onTap = vi.fn();
  const onHold = vi.fn();
  render(<Row onTap={onTap} onHold={onHold} />);
  tapFor(600);
  expect(onHold).toHaveBeenCalledOnce();
  expect(onTap).not.toHaveBeenCalled();
  tapFor(100);
  expect(onTap).toHaveBeenCalledOnce();
});

it("counts a slow tap when there is nothing to hold for", () => {
  const onTap = vi.fn();
  render(<Row onTap={onTap} />);
  tapFor(600);
  expect(onTap).toHaveBeenCalledOnce();
});
