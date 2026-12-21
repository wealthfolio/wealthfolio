import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import {
  ImportProvider,
  useImportContext,
  type DraftActivity,
  type PendingImportAsset,
} from "../context/import-context";
import { ConfirmStep } from "./confirm-step";

const mocks = vi.hoisted(() => ({ createAsset: vi.fn(), importActivities: vi.fn() }));
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  createAsset: mocks.createAsset,
  importActivities: mocks.importActivities,
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts: [] }) }));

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

const pendingAsset: PendingImportAsset = {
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
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.createAsset.mockResolvedValue({ id: "asset-newco" });
});

// Renders Confirm for one checked draft and clicks Import.
function importCheckedDraft(drafts: DraftActivity[], asset?: PendingImportAsset) {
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
    latest.dispatch({ type: "SET_DRAFT_ACTIVITIES", payload: drafts });
    if (asset) latest.dispatch({ type: "SET_PENDING_IMPORT_ASSET", payload: asset });
  });
  act(() => latest.dispatch({ type: "MARK_VALIDATED", payload: latest.state.draftRevision }));
  fireEvent.click(screen.getByRole("button", { name: /Import 1 Activity/i }));
  return () => latest.state;
}

// The check ran before the asset existed; once Confirm attaches its id, going
// back to Review must check again rather than reuse that result.
it("asks for a new check after attaching created assets to the drafts", async () => {
  mocks.importActivities.mockReturnValue(new Promise(() => {}));
  const state = importCheckedDraft([draft], pendingAsset);

  await waitFor(() => expect(mocks.importActivities).toHaveBeenCalled());
  expect(state().draftActivities[0].assetId).toBe("asset-newco");
  expect(state().lastValidatedRevision).not.toBe(state().draftRevision);
});

// A failed import (such as for a deleted account) means the check no longer
// holds: back on Review, Continue must check again to show the affected rows.
it("asks for a new check after the import fails", async () => {
  mocks.importActivities.mockRejectedValue(new Error("Account not found"));
  const state = importCheckedDraft([{ ...draft, assetId: "asset-newco" }]);

  await screen.findByText("Account not found");
  expect(state().lastValidatedRevision).toBeNull();
});
