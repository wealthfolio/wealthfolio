import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";

import { useBrokerLogos, useInstitutionNames } from "./use-institutions";

const getInstitutions = vi.hoisted(() => vi.fn());
vi.mock("@/adapters", () => ({ getInstitutions }));

it("does not wait for institution names it was not asked for while the logos load", async () => {
  let respond: (institutions: unknown[]) => void = () => undefined;
  getInstitutions.mockReturnValue(new Promise((resolve) => (respond = resolve)));
  const client = new QueryClient();
  const { result } = renderHook(
    () => ({ logos: useBrokerLogos(), names: useInstitutionNames(false) }),
    {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    },
  );
  expect(result.current.names.isLoading).toBe(false);

  respond([
    { id: "IBKR", name: "Interactive Brokers", logoUrl: "https://logos.test/ibkr.png" },
    { id: "bank", name: "Bank", logoUrl: null },
  ]);
  await waitFor(() => expect(result.current.logos.get("IBKR")).toBe("https://logos.test/ibkr.png"));
  expect(result.current.logos.get("bank")).toBeUndefined();
});
