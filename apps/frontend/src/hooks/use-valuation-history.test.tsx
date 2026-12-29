import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";

import { getHistoricalValuations } from "@/adapters";
import type { AccountValuation } from "@/lib/types";

import { useValuationHistory } from "./use-valuation-history";

vi.mock("@/adapters", () => ({ getHistoricalValuations: vi.fn() }));

it("says when its rows are still the previous range's", async () => {
  const client = new QueryClient();
  const rows = [{ valuationDate: "2026-10-01" }] as AccountValuation[];
  vi.mocked(getHistoricalValuations).mockResolvedValueOnce(rows);
  const { result, rerender } = renderHook(
    ({ from }) => useValuationHistory({ from, to: new Date(2026, 11, 21) }),
    {
      initialProps: { from: new Date(2026, 8, 21) },
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    },
  );
  await waitFor(() => expect(result.current.valuationHistory).toEqual(rows));
  expect(result.current.isPlaceholderData).toBe(false);

  vi.mocked(getHistoricalValuations).mockReturnValueOnce(new Promise(() => undefined));
  rerender({ from: new Date(2025, 11, 21) });
  expect(result.current).toMatchObject({ valuationHistory: rows, isPlaceholderData: true });
});
