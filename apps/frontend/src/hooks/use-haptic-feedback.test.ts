// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useHapticFeedback, useHapticFeedbackSetting } from "./use-haptic-feedback";

const haptics = vi.hoisted(() => ({
  selectionFeedback: vi.fn(() => Promise.resolve()),
  vibrate: vi.fn(() => Promise.resolve()),
}));
const platform = vi.hoisted(() => ({ isMobile: true, isTauri: true }));

vi.mock("@tauri-apps/plugin-haptics", () => haptics);
vi.mock("./use-platform", () => ({ usePlatform: () => platform }));

beforeEach(() => {
  localStorage.clear();
  vi.clearAllMocks();
  platform.isMobile = true;
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 20));

it("vibrates on a phone until it is switched off, and again once it is back on", async () => {
  const setting = renderHook(() => useHapticFeedbackSetting());
  const { result } = renderHook(() => useHapticFeedback());

  result.current.triggerHaptic();
  await vi.waitFor(() => expect(haptics.selectionFeedback).toHaveBeenCalledTimes(1));

  // Callers already on screen follow the switch without rendering again.
  act(() => setting.result.current[1](false));
  result.current.triggerHaptic();
  result.current.triggerHapticPattern(1);
  await flush();
  expect(haptics.selectionFeedback).toHaveBeenCalledTimes(1);
  expect(haptics.vibrate).not.toHaveBeenCalled();

  act(() => setting.result.current[1](true));
  result.current.triggerHaptic();
  result.current.triggerHapticPattern(1);
  await vi.waitFor(() => expect(haptics.selectionFeedback).toHaveBeenCalledTimes(2));
  await vi.waitFor(() => expect(haptics.vibrate).toHaveBeenCalledTimes(1));
});

it("never vibrates on a desktop", async () => {
  platform.isMobile = false;
  const { result } = renderHook(() => useHapticFeedback());
  result.current.triggerHaptic();
  result.current.triggerHapticPattern(1);
  await flush();
  expect(haptics.selectionFeedback).not.toHaveBeenCalled();
  expect(haptics.vibrate).not.toHaveBeenCalled();
});
