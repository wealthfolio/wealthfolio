import { render, screen } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { expect, it, vi } from "vitest";
import type { AlternativeAssetHolding, Asset } from "@/lib/types";
import type { LoanActionCallbacks } from "./alternative-assets/hooks/use-loan-actions";
import { AlternativeAssetContent } from "./alternative-asset-content";

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "UTC", baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-alternative-assets", () => ({
  useAlternativeHoldings: () => ({ data: [] }),
  useLinkedLiabilities: () => ({ data: [] }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("./hooks/use-quote-mutations", () => ({ useQuoteMutations: () => ({}) }));
vi.mock("./alternative-assets/hooks/use-loan-calculation", () => ({
  useLoanCalculation: () => ({ data: null }),
  useLoanToday: () => "2026-01-01",
}));

const queryClient = new QueryClient();
const content = (metadata: Record<string, unknown>) => (
  <QueryClientProvider client={queryClient}>
    <AlternativeAssetContent
      assetId="house"
      assetProfile={{ id: "house" } as Asset}
      holding={
        {
          id: "house",
          kind: "property",
          name: "House",
          symbol: "Property",
          currency: "USD",
          marketValue: "500000",
          valuationDate: "2026-01-01T00:00:00Z",
          metadata,
        } as unknown as AlternativeAssetHolding
      }
      quoteHistory={[]}
      activeTab="overview"
      loanActions={{} as LoanActionCallbacks}
      onEditDetails={vi.fn()}
    />
  </QueryClientProvider>
);

it("shows the user's share only for a partly owned asset", () => {
  const { rerender } = render(content({ ownership_pct: "50" }));
  expect(screen.getByText("Ownership %").parentElement).toHaveTextContent("50%");
  rerender(content({}));
  expect(screen.queryByText("Ownership %")).not.toBeInTheDocument();
});
