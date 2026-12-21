import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { describe, expect, it, vi } from "vitest";

import type { Account } from "@/lib/types";
import { AccountType, ImportFormat } from "@/lib/constants";
import { useStepValidation } from "./activity-import-page";
import {
  ImportProvider,
  setMapping,
  setParsedData,
  setSelectedTemplate,
  setStep,
  useImportContext,
} from "./context";
import { getActivityImportProfileForAccountType } from "./utils/activity-import-profile";
import { createDefaultActivityMapping } from "./utils/default-activity-template";

// The page module pulls in the adapters; nothing here calls them
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getAccounts: vi.fn(),
  listImportTemplates: vi.fn(),
  parseStatement: vi.fn(),
}));

const profile = getActivityImportProfileForAccountType(AccountType.SECURITIES);
const accounts = [{ id: "account-1" }] as Account[];
const headers = ["effective_date", "account_id", "activity_type", "symbol"];
// Types and symbols no mapping covers: the importer reads them.
const rows = [
  ["2026-01-02", "WK1", "MysteryEvent", "NOT A TICKER"],
  ["2026-01-03", "", "Trade", "VFV"],
];

interface Case {
  detectedImporters: string[];
  accountMappings: Record<string, string>;
}

function Harness({ detectedImporters, accountMappings }: Case) {
  const { state, dispatch } = useImportContext();
  const canProceed = useStepValidation(false, profile, accounts);

  useEffect(() => {
    dispatch(
      setMapping({
        ...createDefaultActivityMapping("account-1"),
        fieldMappings: {
          [ImportFormat.ACCOUNT]: "account_id",
          [ImportFormat.ACTIVITY_TYPE]: "activity_type",
        },
        activityMappings: {},
        accountMappings,
      }),
    );
    dispatch(setParsedData(headers, rows, detectedImporters));
    dispatch(setSelectedTemplate("system_wealthsimple", "SYSTEM"));
    dispatch(setStep("mapping"));
  }, [accountMappings, detectedImporters, dispatch]);

  return state.parsedRows.length > 0 ? (
    <output data-testid="can-proceed">{String(canProceed)}</output>
  ) : null;
}

async function canProceed(testCase: Case) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { unmount } = render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="account-1">
        <Harness {...testCase} />
      </ImportProvider>
    </QueryClientProvider>,
  );
  const text = (await screen.findByTestId("can-proceed")).textContent;
  unmount();
  return text === "true";
}

describe("mapping step validation with a built-in importer", () => {
  it("needs only the file's accounts, not its types or symbols", async () => {
    expect(
      await canProceed({
        detectedImporters: ["wealthsimple"],
        accountMappings: { WK1: "account-1" },
      }),
    ).toBe(true);
  });

  it("waits for every account in the file", async () => {
    expect(await canProceed({ detectedImporters: ["wealthsimple"], accountMappings: {} })).toBe(
      false,
    );
  });

  it("refuses a file the importer doesn't recognize", async () => {
    expect(await canProceed({ detectedImporters: [], accountMappings: { WK1: "account-1" } })).toBe(
      false,
    );
  });
});
