import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@/test/render";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { checkHoldingsImport } from "@/adapters";
import { HoldingsConfirmStep } from "./holdings-confirm-step";

const { useImportContext } = vi.hoisted(() => ({ useImportContext: vi.fn() }));

vi.mock("../context", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../context")>()),
  useImportContext,
}));
vi.mock("@/adapters", () => ({
  checkHoldingsImport: vi.fn(),
  createAsset: vi.fn(),
  importHoldingsCsv: vi.fn(),
  saveAccountImportMapping: vi.fn(),
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
}));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [{ id: "broker", name: "Brokerage" }] }),
}));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => true }));

describe("HoldingsConfirmStep on a phone", () => {
  it("covers the screen while the snapshots are written, so Back can't leave mid-write", () => {
    vi.mocked(checkHoldingsImport).mockReturnValue(new Promise(() => undefined));
    useImportContext.mockReturnValue({
      dispatch: vi.fn(),
      state: {
        accountId: "broker",
        headers: ["date", "symbol", "quantity", "avgCost", "currency"],
        parsedRows: [["2026-03-02", "AAPL", "3", "180", "USD"]],
        mapping: {
          fieldMappings: {
            date: "date",
            symbol: "symbol",
            quantity: "quantity",
            avgCost: "avgCost",
            currency: "currency",
          },
        },
        parseConfig: { dateFormat: "auto", decimalSeparator: ".", thousandsSeparator: "," },
        draftActivities: [],
        pendingImportAssets: {},
        assetPreviewItems: [],
      },
    });
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <HoldingsConfirmStep />
        </QueryClientProvider>
      </MemoryRouter>,
    );
    expect(screen.queryByRole("dialog")).toBeNull();

    const bar = screen.getByTestId("phone-step-bar");
    fireEvent.click(within(bar).getByRole("button", { name: "Import 1 Snapshot" }));

    expect(screen.getByRole("dialog")).toHaveTextContent("Preparing assets...");
  });
});
