import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { ImportProvider, useImportContext, type DraftActivity } from "../context/import-context";
import { ConfirmStep } from "./confirm-step";

const mocks = vi.hoisted(() => ({ createAsset: vi.fn(), importActivities: vi.fn() }));
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  createAsset: mocks.createAsset,
  importActivities: mocks.importActivities,
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
}));

const draft: DraftActivity = {
  rowIndex: 0,
  rawRow: [],
  activityDate: "2026-01-01",
  activityType: "BUY",
  symbol: "NEWCO",
  quantity: "1",
  unitPrice: "100",
  currency: "GBP",
  accountId: "account-1",
  importAssetKey: "NEWCO",
  status: "valid",
  isEdited: false,
  errors: {},
  warnings: {},
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.createAsset.mockResolvedValue({ id: "asset-newco" });
  mocks.importActivities.mockRejectedValue(new Error("Import failed"));
});

// The check ran before the asset existed; once Confirm attaches its id, going
// back to Review must check again rather than reuse that result.
it("asks for a new check after attaching created assets to the drafts", async () => {
  let latest!: ReturnType<typeof useImportContext>;
  function Probe() {
    latest = useImportContext();
    return null;
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ImportProvider>
        <Probe />
        <ConfirmStep />
      </ImportProvider>
    </QueryClientProvider>,
  );
  act(() => {
    latest.dispatch({ type: "SET_STEP", payload: "confirm" });
    latest.dispatch({ type: "SET_DRAFT_ACTIVITIES", payload: [draft] });
    latest.dispatch({
      type: "SET_PENDING_IMPORT_ASSET",
      payload: {
        key: "NEWCO",
        source: "auto",
        draft: {
          kind: "INVESTMENT",
          name: "NewCo",
          displayCode: "NEWCO",
          isActive: true,
          quoteMode: "MARKET",
          quoteCcy: "GBp",
          instrumentType: "EQUITY",
          instrumentSymbol: "NEWCO",
        },
      },
    });
  });
  act(() => latest.dispatch({ type: "MARK_VALIDATED", payload: latest.state.draftRevision }));

  fireEvent.click(screen.getByRole("button", { name: /Import 1 Activity/i }));

  await waitFor(() => expect(mocks.importActivities).toHaveBeenCalled());
  await waitFor(() => expect(latest.state.draftActivities[0].assetId).toBe("asset-newco"));
  expect(latest.state.lastValidatedRevision).not.toBe(latest.state.draftRevision);
});
