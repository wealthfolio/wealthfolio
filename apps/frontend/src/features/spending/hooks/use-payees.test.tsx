import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";

import { useSetActivityPayees } from "./use-payees";

const mocks = vi.hoisted(() => ({ set: vi.fn() }));
vi.mock("../adapters/payees", () => ({ setActivityPayees: mocks.set, createPayee: vi.fn() }));
vi.mock("../lib/invalidation", () => ({ invalidateSpendingCaches: vi.fn() }));

function setPayees() {
  const client = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return renderHook(() => useSetActivityPayees(), { wrapper }).result.current.mutateAsync;
}

beforeEach(() => mocks.set.mockReset().mockResolvedValue(undefined));

it("categorizes by the new payee unless told to leave categories alone", async () => {
  const set = setPayees();
  await set({ activityIds: ["a1"], payee: { id: "p-1" } });
  expect(mocks.set).toHaveBeenLastCalledWith(["a1"], "p-1");

  // Putting a payee back after a reset, which changed no category.
  await set({ activityIds: ["a1"], payee: { id: "p-1" }, categorize: false });
  expect(mocks.set).toHaveBeenLastCalledWith(["a1"], "p-1", false);
});
