import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { getAccountImportMapping, listImportTemplates, parseStatement } from "@/adapters";
import type { Account, ParseConfig } from "@/lib/types";
import { ImportProvider, setParseConfig, useImportContext } from "../context";
import { UploadStep } from "./upload-step";

const { accounts } = vi.hoisted(() => {
  const account = (id: string, name: string): Account => ({
    id,
    name,
    accountType: "SECURITIES",
    currency: "USD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    createdAt: new Date(0),
    updatedAt: new Date(0),
  });
  return { accounts: [account("broker", "Broker"), account("savings", "Savings")] };
});

vi.mock("@/adapters", () => ({
  parseStatement: vi.fn(),
  listImportTemplates: vi.fn(),
  getAccountImportMapping: vi.fn(),
  linkAccountTemplate: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: true, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => true,
}));
vi.mock("@/components/account-selector", () => ({
  AccountSelector: () => <span>desktop account selector</span>,
}));
vi.mock("../components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));

async function fakeParseStatement(file: File, config: ParseConfig) {
  const [headers, ...rows] = (await file.text())
    .trim()
    .split("\n")
    .map((line) => line.split(","));
  return { headers, rows, detectedConfig: config, errors: [], rowCount: rows.length };
}

function AccountProbe() {
  const { state, dispatch } = useImportContext();
  return (
    <>
      <output data-testid="account-id">{state.accountId}</output>
      {/* What a template with its own date format does to the parse settings */}
      <button type="button" onClick={() => dispatch(setParseConfig({ dateFormat: "YYYY/DD/MM" }))}>
        Apply template format
      </button>
    </>
  );
}

function renderUploadStep(initialAccountId?: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container } = render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId={initialAccountId}>
        <UploadStep />
        <AccountProbe />
      </ImportProvider>
    </QueryClientProvider>,
  );
  const input = container.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error("file input not found");
  return { input };
}

beforeEach(() => {
  vi.mocked(parseStatement).mockReset();
  vi.mocked(parseStatement).mockImplementation(fakeParseStatement);
  vi.mocked(listImportTemplates).mockResolvedValue([]);
  vi.mocked(getAccountImportMapping).mockRejectedValue(new Error("no saved mapping"));
});

describe("UploadStep on a phone", () => {
  it("picks the import's account from an Account row, not the comparison sheet", async () => {
    renderUploadStep();

    expect(screen.queryByText("desktop account selector")).toBeNull();
    expect(screen.queryByText("Add account")).toBeNull();
    const accountRow = screen.getByRole("button", { name: /^Account/ });
    expect(accountRow).toHaveTextContent("Select an account");

    fireEvent.click(accountRow);
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).queryByText(/comparison/i)).toBeNull();
    // Group headings are translated, not raw account types.
    expect(within(sheet).getByText("Securities Accounts")).toBeInTheDocument();
    fireEvent.click(within(sheet).getByRole("button", { name: /Savings/ }));

    await waitFor(() => expect(screen.getByTestId("account-id")).toHaveTextContent("savings"));
    expect(screen.getByRole("button", { name: /^Account/ })).toHaveTextContent("Savings");
  });

  it("previews the first rows as fields instead of a table", async () => {
    const { input } = renderUploadStep("broker");
    const file = new File(
      [
        "Date,Symbol,Quantity\n2026-01-01,AAA,1\n2026-01-02,BBB,2\n2026-01-03,CCC,3\n2026-01-04,DDD,4\n",
      ],
      "trades.csv",
      { type: "text/csv" },
    );
    fireEvent.change(input, { target: { files: [file] } });

    const rows = await screen.findAllByTestId("phone-preview-row");
    expect(rows).toHaveLength(3);
    expect(within(rows[0]).getByText("Symbol")).toBeInTheDocument();
    expect(within(rows[0]).getByText("AAA")).toBeInTheDocument();
    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.getByText("trades.csv")).toBeInTheDocument();
  });

  it("shows a custom date format set after Upload opened in Parse Settings", async () => {
    renderUploadStep("broker");

    fireEvent.click(screen.getByRole("button", { name: "Apply template format" }));
    fireEvent.click(screen.getByRole("button", { name: /^Parse Settings/ }));
    const sheet = await screen.findByRole("dialog");

    expect(within(sheet).getByRole("textbox", { name: "Date format" })).toHaveValue("YYYY/DD/MM");
  });
});
