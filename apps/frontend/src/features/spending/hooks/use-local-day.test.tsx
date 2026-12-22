import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useLocalDay } from "./use-local-day";

describe("useLocalDay", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-09T23:59:30Z"));
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("moves to the next day at local midnight while the page stays open", () => {
    const { result } = renderHook(() => useLocalDay("UTC"));
    expect(result.current).toBe("2026-03-09");

    act(() => {
      vi.advanceTimersByTime(60_000);
    });

    expect(result.current).toBe("2026-03-10");
  });

  it("reads the day in the given time zone", () => {
    const { result } = renderHook(() => useLocalDay("Asia/Tokyo"));
    expect(result.current).toBe("2026-03-10");
  });
});
