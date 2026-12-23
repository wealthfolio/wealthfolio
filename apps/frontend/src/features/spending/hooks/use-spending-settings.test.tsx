import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";

import { QueryKeys } from "@/lib/query-keys";
import { useSpendingSettingsMutation } from "./use-spending-settings";

vi.mock("../adapters/settings", () => ({
  getSpendingSettings: vi.fn(),
  updateSpendingSettings: () =>
    Promise.resolve({ enabled: true, accountIds: ["checking"], excludedCategoryIds: [] }),
}));

it("refreshes the accounts after a save, as each one stores its own choice", async () => {
  const client = new QueryClient();
  client.setQueryData([QueryKeys.ACCOUNTS, true], []);
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const { result } = renderHook(() => useSpendingSettingsMutation({ silent: true }), { wrapper });

  result.current.mutate({ accountIds: ["checking"] });

  await waitFor(() =>
    expect(client.getQueryState([QueryKeys.ACCOUNTS, true])?.isInvalidated).toBe(true),
  );
});
