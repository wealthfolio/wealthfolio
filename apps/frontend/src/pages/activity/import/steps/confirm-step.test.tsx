import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setStep, type DraftActivity } from "../context";
import { ConfirmStep } from "./confirm-step";

const { mutate, isPhone, useImportContext, mutationOptions } = vi.hoisted(() => ({
  mutate: vi.fn(),
  isPhone: { value: true },
  useImportContext: vi.fn(),
  mutationOptions: {
    current: null as null | { onSuccess?: (activities: unknown[], result: unknown) => void },
  },
}));

vi.mock("../context", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../context")>()),
  useImportContext,
}));
vi.mock("../hooks/use-activity-import-mutations", () => ({
  useActivityImportMutations: (options: typeof mutationOptions.current) => {
    mutationOptions.current = options;
    return { confirmImportMutation: { mutate, isPending: false } };
  },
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

  it("counts only the rows the import adds: duplicates when imported anyway", () => {
    useImportContext.mockReturnValue({
      dispatch: vi.fn(),
      state: {
        accountId: "broker",
        draftActivities: [
          draft(0),
          draft(1, { status: "duplicate" }),
          draft(2, { status: "duplicate", forceImport: true }),
        ],
        assetPreviewItems: [],
        pendingImportAssets: {},
      },
    });
    render(<ConfirmStep />);

    expect(screen.getByTestId("phone-summary-lead")).toHaveTextContent("2");
    const bar = screen.getByTestId("phone-step-bar");
    expect(within(bar).getByRole("button", { name: "Import 2 Activities" })).toBeInTheDocument();
    // The dropped duplicate is left out, not imported with a warning.
    expect(screen.getByText("Duplicates")).toBeInTheDocument();
    expect(screen.queryByText(/will still be imported/)).toBeNull();
  });

  it("counts only the rows the import adds on wider screens too", () => {
    isPhone.value = false;
    const rows = [
      draft(0),
      draft(1, { status: "duplicate" }),
      draft(2, { status: "duplicate", forceImport: true }),
      draft(3, { status: "warning" }),
    ];
    const context = useImportContext() as { state: object };
    const withRows = (draftActivities: DraftActivity[]) =>
      useImportContext.mockReturnValue({
        ...context,
        state: { ...context.state, draftActivities },
      });
    withRows(rows);
    const { unmount } = render(<ConfirmStep />);

    expect(screen.getByText("To Import").parentElement).toHaveTextContent("To Import3");
    expect(screen.getByText("Skipped").parentElement).toHaveTextContent("Skipped1");
    expect(screen.getByRole("button", { name: "Import 3 Activities" })).toBeEnabled();
    expect(screen.getByRole("alert")).toHaveTextContent("3 activities ready to import");
    expect(screen.getByText("Duplicates").parentElement).toHaveTextContent("Duplicates1");
    unmount();

    withRows([draft(0, { status: "duplicate" })]);
    render(<ConfirmStep />);
    expect(screen.getByRole("button", { name: "Import 0 Activities" })).toBeDisabled();
  });

  it("ends on the result once the write is done, wherever Back left the wizard", () => {
    const dispatch = vi.fn();
    useImportContext.mockReturnValue({ ...useImportContext(), dispatch });
    render(<ConfirmStep />);

    mutationOptions.current?.onSuccess?.([], {
      activities: [],
      importRunId: "run-1",
      summary: { success: true, imported: 2, skipped: 0, duplicates: 0 },
    });
    expect(dispatch).toHaveBeenLastCalledWith(setStep("result"));
  });

  it("counts a dropped duplicate once in the result: the backend reports it", () => {
    const dispatch = vi.fn();
    useImportContext.mockReturnValue({
      dispatch,
      state: {
        accountId: "broker",
        draftActivities: [
          draft(0),
          draft(1, { status: "duplicate" }),
          draft(2, { status: "skipped", skipReason: "Manual" }),
        ],
        assetPreviewItems: [],
        pendingImportAssets: {},
      },
    });
    render(<ConfirmStep />);

    mutationOptions.current?.onSuccess?.([], {
      activities: [],
      importRunId: "run-1",
      summary: { success: true, imported: 1, skipped: 1, duplicates: 1 },
    });
    const [[action]] = dispatch.mock.calls.filter(
      ([call]) => (call as { type: string }).type === "SET_IMPORT_RESULT",
    ) as [[{ payload: { stats: Record<string, number> } }]];
    // The backend's dropped duplicate, plus the row never sent
    expect(action.payload.stats).toMatchObject({
      total: 3,
      imported: 1,
      skipped: 2,
      duplicates: 1,
    });
  });

  it("keeps the tiles and its own Back and Import buttons on wider screens", () => {
    isPhone.value = false;
    render(<ConfirmStep />);

    expect(screen.queryByTestId("phone-step-bar")).toBeNull();
    expect(screen.getByRole("button", { name: /Back/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import 2 Activities" })).toBeInTheDocument();
  });
});
