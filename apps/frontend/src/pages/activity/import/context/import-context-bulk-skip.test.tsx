import { act, render } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { ActivityImport } from "@/lib/types";
import { bulkForceImportDrafts, bulkSkipDrafts, bulkUnskipDrafts } from "./import-actions";
import { ImportProvider, useImportContext, type DraftActivity } from "./import-context";

const mocks = vi.hoisted(() => ({ check: vi.fn() }));
vi.mock("@/adapters", () => ({
  checkActivitiesImport: mocks.check,
  previewImportAssets: vi.fn(),
  logger: { error: vi.fn() },
}));

function draft(index: number): DraftActivity {
  return {
    rowIndex: index,
    rawRow: [],
    activityDate: "2026-01-01",
    activityType: "DEPOSIT",
    amount: "10",
    currency: "USD",
    accountId: "account-1",
    status: "valid",
    isEdited: false,
    errors: {},
    warnings: {},
  };
}

async function checkedDrafts() {
  let latest!: ReturnType<typeof useImportContext>;
  function Probe() {
    latest = useImportContext();
    return null;
  }
  render(
    <ImportProvider>
      <Probe />
    </ImportProvider>,
  );
  act(() => {
    latest.dispatch({ type: "SET_STEP", payload: "review" });
    latest.dispatch({ type: "SET_DRAFT_ACTIVITIES", payload: [draft(0), draft(1)] });
  });
  await act(async () => {
    await latest.validateDrafts(latest.state.draftActivities);
  });
  return () => latest;
}

const isCurrent = (context: ReturnType<typeof useImportContext>) =>
  context.state.lastValidatedRevision === context.state.draftRevision;

beforeEach(() => {
  vi.resetAllMocks();
  mocks.check.mockImplementation(async ({ activities }: { activities: ActivityImport[] }) =>
    activities.map((activity) => ({ ...activity, isValid: true })),
  );
});

it("keeps the last check when rows are imported anyway", async () => {
  const context = await checkedDrafts();
  expect(isCurrent(context())).toBe(true);

  act(() => context().dispatch(bulkForceImportDrafts([1])));

  expect(context().state.draftActivities[1].forceImport).toBe(true);
  expect(isCurrent(context())).toBe(true);
});

// Skipping can leave a row marked as a duplicate of the row just skipped.
it("asks for a new check after rows are skipped", async () => {
  const context = await checkedDrafts();

  act(() => context().dispatch(bulkSkipDrafts([0])));

  expect(context().state.draftActivities.map((d) => d.status)).toEqual(["skipped", "valid"]);
  expect(isCurrent(context())).toBe(false);
});

it("asks for a new check after rows are unskipped", async () => {
  const context = await checkedDrafts();
  act(() => context().dispatch(bulkSkipDrafts([0, 1])));
  await act(async () => {
    await context().validateDrafts(context().state.draftActivities);
  });
  expect(isCurrent(context())).toBe(true);

  act(() => context().dispatch(bulkUnskipDrafts([0, 1])));

  expect(context().state.draftActivities.map((d) => d.status)).toEqual(["valid", "valid"]);
  expect(isCurrent(context())).toBe(false);
});
