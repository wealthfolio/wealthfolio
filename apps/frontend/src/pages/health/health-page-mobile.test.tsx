import type { HealthIssue, HealthStatus, Quote } from "@/lib/types";
import { useQuoteMutations } from "@/pages/asset/hooks/use-quote-mutations";
import { MobileStackOutlet } from "@/pages/layouts/mobile-stack/mobile-stack-outlet";
import { MobileStackProvider } from "@/pages/layouts/mobile-stack/mobile-stack-provider";
import { stackTabsFor } from "@/pages/layouts/mobile-stack/stack-config";
import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { DirectionProvider } from "@wealthfolio/ui";
import { MemoryRouter } from "react-router-dom";
import { expect, it, vi } from "vitest";
import HealthPage from "./health-page";

const adapters = vi.hoisted(() => ({ getHealthStatus: vi.fn(), updateQuote: vi.fn() }));

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  ...adapters,
}));
vi.mock("@/context/auth-context", () => ({
  useAuth: () => ({ isAuthenticated: true, statusLoading: false }),
}));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isIOS: false, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => true,
}));
vi.mock("@/app-screen-routes", () => ({
  AppScreenRoutes: ({ location }: { location: { pathname: string } }) => {
    if (location.pathname === "/health") return <HealthPage />;
    if (location.pathname === "/holdings/asset_1") return <QuoteScreen />;
    return null;
  },
}));

const timestamp = "2026-12-11T00:00:00Z";
const quote: Quote = {
  id: "",
  assetId: "asset_1",
  dataSource: "MANUAL",
  currency: "USD",
  timestamp,
  createdAt: timestamp,
  open: 100,
  high: 100,
  low: 100,
  close: 100,
  adjclose: 100,
  volume: 0,
};

function QuoteScreen() {
  const back = useBackNavigation();
  const { saveQuoteMutation } = useQuoteMutations(quote.assetId);
  return (
    <>
      <button onClick={() => saveQuoteMutation.mutate(quote)}>Save quote</button>
      {saveQuoteMutation.isSuccess && <p>Quote saved</p>}
      <button onClick={back}>Back</button>
    </>
  );
}

const issue: HealthIssue = {
  id: "manual_valuation:missing:asset_1",
  severity: "WARNING",
  category: "PRICE_STALENESS",
  title: "Missing manual valuation for Old Barn",
  message: "No quote on record.",
  affectedCount: 1,
  dataHash: "old",
  timestamp,
  diagnostics: [
    {
      fingerprint: "missing-manual-valuation",
      domain: "marketData",
      level: "source",
      code: "MISSING_MANUAL_VALUATION",
      severity: "WARNING",
      title: "Missing manual valuation",
      explanation: "This manual holding needs a price before it can be valued.",
      entities: [],
      evidence: [],
      actions: [
        {
          primary: true,
          kind: "navigate",
          route: "/holdings/asset_1",
          query: { tab: "quotes", healthContext: "price" },
          label: "Add Price",
        },
      ],
    },
  ],
};

function status(issues: HealthIssue[]): HealthStatus {
  return {
    overallSeverity: issues.length ? "WARNING" : "INFO",
    issueCounts: issues.length ? { WARNING: issues.length } : {},
    issues,
    checkedAt: timestamp,
    isStale: false,
    dismissedIssues: [],
  };
}

it.each([
  { outcome: "removed", direction: "ltr" },
  { outcome: "updated", direction: "rtl" },
] as const)(
  "shows current Health after Back when the issue is $outcome ($direction)",
  async ({ outcome, direction }) => {
    const user = userEvent.setup();
    const updated = { ...issue, title: "Updated valuation issue", dataHash: "fresh" };
    adapters.getHealthStatus.mockReset().mockResolvedValue(status([issue]));
    adapters.updateQuote.mockImplementation(async () => {
      adapters.getHealthStatus.mockResolvedValue(status(outcome === "removed" ? [] : [updated]));
    });

    const tabs = ["/dashboard", "/holdings"];
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <DirectionProvider direction={direction}>
        <QueryClientProvider client={queryClient}>
          <MemoryRouter initialEntries={["/dashboard", "/health"]} initialIndex={1}>
            <MobileStackProvider
              config={{ tabs: stackTabsFor(tabs), topLevelPaths: tabs, homeTab: "dashboard" }}
            >
              <MobileStackOutlet scrollProps={{}} />
            </MobileStackProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </DirectionProvider>,
    );

    await user.click(await screen.findByText(issue.title));
    // jsdom can report stack-scoped portals and their neighbors as hidden even on the top screen.
    const sheetContent = () =>
      document.querySelector<HTMLElement>('[data-slot="sheet-content"][data-open]');
    const addPrice = await waitFor(() => {
      const sheet = sheetContent();
      if (!sheet) throw new Error("The issue sheet is closed");
      return within(sheet).getByText("Add Price");
    });
    await user.click(addPrice);

    fireEvent.click(await screen.findByText("Save quote"));
    expect(await screen.findByText("Quote saved")).toBeInTheDocument();
    fireEvent.click(screen.getByText("Back"));

    const top = () => within(document.querySelector<HTMLElement>('[data-stack-role="top"]')!);
    if (outcome === "removed") {
      await waitFor(() => expect(top().getByText("Your Data Looks Great")).toBeInTheDocument());
      await waitFor(() => expect(sheetContent()).not.toBeInTheDocument());
    } else {
      await waitFor(() => expect(top().getByText(updated.title)).toBeInTheDocument());
      await waitFor(() => expect(sheetContent()).toHaveTextContent(updated.title));
    }
  },
);
