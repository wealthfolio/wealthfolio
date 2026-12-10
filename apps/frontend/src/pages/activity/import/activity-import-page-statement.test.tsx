import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { describe, expect, it, vi } from "vitest";

import { getAccounts } from "@/adapters";
import type { Account } from "@/lib/types";
import { AccountType } from "@/lib/constants";
import { useStepValidation } from "./activity-import-page";
import {
  ImportProvider,
  setFile,
  setMapping,
  setParsedData,
  setStatementFormat,
  setStep,
  useImportContext,
  type ImportStep,
} from "./context";
import { StatementAccountStep } from "./steps/statement-account-step";
import { getActivityImportProfileForAccountType } from "./utils/activity-import-profile";
import {
  buildStatementMapping,
  OFX_ACCOUNT_COLUMN,
  statementAccounts,
} from "./utils/statement-accounts";

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getAccounts: vi.fn(),
  listImportTemplates: vi.fn(),
  parseStatement: vi.fn(),
}));
vi.mock("@/components/account-selector", () => ({
  AccountSelector: ({
    selectedAccount,
    setSelectedAccount,
  }: {
    selectedAccount: Account | null;
    setSelectedAccount: (account: Account) => void;
  }) => (
    <button onClick={() => setSelectedAccount(accounts[1])}>
      {selectedAccount?.name ?? "Choose account"}
    </button>
  ),
}));

const profile = getActivityImportProfileForAccountType(AccountType.CASH);
const accounts = [
  { id: "chequing", name: "Chequing", accountType: AccountType.CASH, isActive: true },
  { id: "savings", name: "Savings", accountType: AccountType.CASH, isActive: true },
] as Account[];

// The inspection table the parse returns for a statement of two accounts.
const headers = [OFX_ACCOUNT_COLUMN, "DTPOSTED", "TRNAMT"];
const rows = [
  ["5550001", "20260105", "-60.00"],
  ["5550001", "20260106", "-65.00"],
  ["5550002", "20260131", "1.25"],
];

interface HarnessProps {
  step: ImportStep;
  accountMappings: Record<string, string>;
  isHoldingsMode?: boolean;
}

function Harness({ step, accountMappings, isHoldingsMode = false }: HarnessProps) {
  const { state, dispatch } = useImportContext();
  const canProceed = useStepValidation(isHoldingsMode, profile, accounts);

  useEffect(() => {
    dispatch(setFile(new File(["OFXHEADER:100"], "statement.ofx")));
    dispatch(setStatementFormat("ofx"));
    dispatch(setParsedData(headers, rows));
    dispatch(
      setMapping({
        ...buildStatementMapping(statementAccounts(headers, rows), "", accounts, null),
        accountMappings,
      }),
    );
    dispatch(setStep(step));
  }, [accountMappings, dispatch, step]);

  return state.parsedRows.length > 0 && state.mapping ? (
    <>
      <output data-testid="can-proceed">{String(canProceed)}</output>
      {step === "mapping" && <StatementAccountStep />}
    </>
  ) : null;
}

function renderHarness(props: HarnessProps) {
  vi.mocked(getAccounts).mockResolvedValue(accounts);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="chequing">
        <Harness {...props} />
      </ImportProvider>
    </QueryClientProvider>,
  );
}

const canProceed = async () => (await screen.findByTestId("can-proceed")).textContent === "true";

describe("an OFX statement in the import wizard", () => {
  it("stops at account assignment until every account in the file is assigned", async () => {
    renderHarness({ step: "mapping", accountMappings: { "5550001": "chequing" } });
    expect(await canProceed()).toBe(false);
    expect(screen.getAllByTestId("statement-account-row")).toHaveLength(2);
    expect(await screen.findByText("1 of 2 mapped")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Choose account"));
    expect(await screen.findByText("2 of 2 mapped")).toBeInTheDocument();
    expect(await canProceed()).toBe(true);
  });

  it("isn't taken by a holdings import", async () => {
    renderHarness({ step: "upload", accountMappings: {}, isHoldingsMode: true });
    expect(await canProceed()).toBe(false);
  });
});
