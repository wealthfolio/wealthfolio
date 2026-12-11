import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DraftActivity } from "../context";
import { ConfirmStep } from "./confirm-step";

const { mutate, isPhone, useImportContext } = vi.hoisted(() => ({
  mutate: vi.fn(),
  isPhone: { value: true },
  useImportContext: vi.fn(),
}));

vi.mock("../context", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../context")>()),
  useImportContext,
}));
vi.mock("../hooks/use-activity-import-mutations", () => ({
  useActivityImportMutations: () => ({ confirmImportMutation: { mutate, isPending: false } }),
}));
vi.mock("@/adapters", () => ({ createAsset: vi.fn() }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [{ id: "broker", name: "Brokerage" }] }),
}));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => isPhone.value }));

const draft = (rowIndex: number, overrides: Partial<DraftActivity> = {}): DraftActivity => ({
  rowIndex,
  isEdited: false,
  rawRow: [],
  activityDate: "2026-01-01",
  activityType: "BUY",
  symbol: "AAA",
  assetId: "asset-aaa",
  quantity: "1",
  unitPrice: "10",
  currency: "USD",
  accountId: "broker",
  status: "valid",
  errors: {},
  warnings: {},
  ...overrides,
});

beforeEach(() => {
  mutate.mockReset();
  isPhone.value = true;
  useImportContext.mockReturnValue({
    dispatch: vi.fn(),
    state: {
      accountId: "broker",
      draftActivities: [
        draft(0),
        draft(1, { activityType: "DIVIDEND" }),
        draft(2, { status: "skipped", skipReason: "Manual" }),
      ],
      assetPreviewItems: [],
      pendingImportAssets: {},
    },
  });
});

describe("ConfirmStep", () => {
  it("leads with the count on a phone and imports from the bar, without a Back button", async () => {
    render(<ConfirmStep />);

    expect(screen.getByTestId("phone-summary-lead")).toHaveTextContent("2");
    expect(screen.queryByRole("button", { name: /Back/ })).toBeNull();
    const bar = screen.getByTestId("phone-step-bar");
    fireEvent.click(within(bar).getByRole("button", { name: "Import 2 Activities" }));

    await waitFor(() => expect(mutate).toHaveBeenCalledTimes(1));
    const [{ activities }] = mutate.mock.calls[0] as [{ activities: unknown[] }];
    expect(activities).toHaveLength(2);
  });

  it("keeps the tiles and its own Back and Import buttons on wider screens", () => {
    isPhone.value = false;
    render(<ConfirmStep />);

    expect(screen.queryByTestId("phone-step-bar")).toBeNull();
    expect(screen.getByRole("button", { name: /Back/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import 2 Activities" })).toBeInTheDocument();
  });
});
