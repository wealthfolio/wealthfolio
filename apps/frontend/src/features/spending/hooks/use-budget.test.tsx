import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import { getBudget } from "../adapters/budget";
import { useBudget } from "./use-budget";

vi.mock("../adapters/budget", () => ({ getBudget: vi.fn().mockResolvedValue({}) }));

describe("useBudget", () => {
  it("reads the snapshot again when the day it is for changes", async () => {
    const queryClient = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { rerender } = renderHook(({ day }) => useBudget("2026-03", day), {
      wrapper,
      initialProps: { day: "2026-03-09" },
    });
    await waitFor(() => expect(getBudget).toHaveBeenCalledTimes(1));

    rerender({ day: "2026-03-10" });

    await waitFor(() => expect(getBudget).toHaveBeenCalledTimes(2));
    expect(getBudget).toHaveBeenLastCalledWith("2026-03");
  });

  it("keeps the period's snapshot on screen across a new day, but not into another period", async () => {
    vi.mocked(getBudget).mockResolvedValue({ periodKey: "loaded" } as never);
    const queryClient = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result, rerender } = renderHook(({ period, day }) => useBudget(period, day), {
      wrapper,
      initialProps: { period: "2026-03", day: "2026-03-09" },
    });
    await waitFor(() => expect(result.current.data).toBeDefined());

    vi.mocked(getBudget).mockReturnValue(new Promise(() => undefined));
    rerender({ period: "2026-03", day: "2026-03-10" });
    expect(result.current.data).toBeDefined();
    expect(result.current.isPlaceholderData).toBe(true);

    rerender({ period: "2026-04", day: "2026-03-10" });
    expect(result.current.data).toBeUndefined();
  });
});
