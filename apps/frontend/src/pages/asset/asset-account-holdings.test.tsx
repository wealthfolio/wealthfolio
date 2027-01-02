import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, expect, it, vi } from "vitest";
import { render, screen } from "@/test/render";
import { AssetAccountHoldings, AssetSnapshotHistory } from "./asset-account-holdings";
import type { Holding } from "@/lib/types";

const mocks = vi.hoisted(() => ({
  getScope: vi.fn(),
  getSnapshotByDate: vi.fn(),
  getSnapshots: vi.fn(),
  mobile: false,
  trackingMode: "TRANSACTIONS",
}));
vi.mock("@/adapters", () => ({
  getAssetHoldingsScope: mocks.getScope,
  deleteSnapshot: vi.fn(),
  getSnapshotByDate: mocks.getSnapshotByDate,
  getSnapshots: mocks.getSnapshots,
  saveManualHoldings: vi.fn(),
}));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    accounts: [{ id: "healthy", name: "Healthy account", trackingMode: mocks.trackingMode }],
  }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => mocks.mobile }));

beforeEach(() => {
  mocks.mobile = false;
  mocks.trackingMode = "TRANSACTIONS";
  mocks.getScope.mockReset();
});

it.each([false, true])(
  "retains healthy asset rows and reports incomplete peers on mobile=%s",
  async (mobile) => {
    mocks.mobile = mobile;
    const holding = {
      id: "row",
      accountId: "healthy",
      quantity: 2,
      localCurrency: "CAD",
      marketValue: { local: 110, base: 110 },
      costBasis: { local: 100, base: 100 },
      totalGain: { local: 10, base: 10 },
      totalGainPct: 0.1,
    } as Holding;
    mocks.getScope.mockResolvedValue({
      holdings: [holding],
      incompleteAccounts: [
        { accountId: "other", status: "pending", reasonCode: "CALCULATION_REQUIRED" },
      ],
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <AssetAccountHoldings assetId="asset" baseCurrency="CAD" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("Healthy account")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(/calculations are incomplete/i);
    expect(mocks.getScope).toHaveBeenCalledTimes(1);
  },
);

it.each([false, true])(
  "shows a bond's snapshot cost on the quote's scale on mobile=%s",
  async (mobile) => {
    mocks.mobile = mobile;
    mocks.trackingMode = "HOLDINGS";
    const bond = {
      id: "row",
      accountId: "healthy",
      instrument: { id: "asset", symbol: "BOND" },
      quantity: 10_000,
      contractMultiplier: 0.01,
      localCurrency: "CAD",
      marketValue: { local: 9_850, base: 9_850 },
      costBasis: { local: 9_900, base: 9_900 },
    } as Holding;
    mocks.getScope.mockResolvedValue({ holdings: [bond], incompleteAccounts: [] });
    mocks.getSnapshots.mockResolvedValue([
      {
        id: "snap",
        snapshotDate: "2026-12-08",
        isDateValid: true,
        source: "BROKER_IMPORTED",
        positionCount: 1,
      },
    ]);
    mocks.getSnapshotByDate.mockResolvedValue([bond]);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <AssetSnapshotHistory assetId="asset" baseCurrency="CAD" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText(/99\.00/)).toBeInTheDocument();
    expect(screen.queryByText(/0\.99/)).not.toBeInTheDocument();
  },
);
