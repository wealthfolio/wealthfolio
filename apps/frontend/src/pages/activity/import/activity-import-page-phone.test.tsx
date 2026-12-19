import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@/test/render";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  getAccountImportMapping,
  getAccounts,
  listImportTemplates,
  parseStatement,
} from "@/adapters";
import type { Account, ParseConfig } from "@/lib/types";
import {
  MobileStackContext,
  StackScreenContext,
  type MobileStackContextValue,
} from "@/pages/layouts/mobile-stack/mobile-stack-contexts";
import { ActivityImportPageV2 } from "./activity-import-page";
import { interpretStatementDrafts } from "./utils/statement-drafts";

const { accounts } = vi.hoisted(() => ({
  accounts: [
    {
      id: "broker",
      name: "Broker",
      accountType: "SECURITIES",
      currency: "USD",
      isDefault: false,
      isActive: true,
      isArchived: false,
      trackingMode: "TRANSACTIONS",
      createdAt: new Date(0),
      updatedAt: new Date(0),
    },
  ] satisfies Account[],
}));

vi.mock("@/adapters", () => ({
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
  isTauri: false,
  isWeb: true,
  getPlatform: vi.fn(),
  getAccounts: vi.fn(),
  parseStatement: vi.fn(),
  listImportTemplates: vi.fn(),
  getAccountImportMapping: vi.fn(),
  linkAccountTemplate: vi.fn().mockResolvedValue(undefined),
  saveAccountImportMapping: vi.fn().mockResolvedValue(undefined),
  saveImportTemplate: vi.fn().mockResolvedValue(undefined),
  deleteImportTemplate: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: true, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => true,
}));
vi.mock("@/components/account-selector", () => ({ AccountSelector: () => null }));
vi.mock("./components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));
vi.mock("./utils/statement-drafts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./utils/statement-drafts")>()),
  interpretStatementDrafts: vi.fn(),
}));

async function fakeParseStatement(file: File, config: ParseConfig) {
  const [headers, ...rows] = (await file.text())
    .trim()
    .split("\n")
    .map((line) => line.split(","));
  return { headers, rows, detectedConfig: config, errors: [], rowCount: rows.length };
}

const SCREEN = "activity:1";

function renderPage() {
  const markUnsaved = vi.fn();
  const stack = {
    guardScreen: vi.fn(() => () => undefined),
    markUnsaved,
  } as unknown as MobileStackContextValue;
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container } = render(
    <MemoryRouter initialEntries={["/import?account=broker"]}>
      <QueryClientProvider client={queryClient}>
        <MobileStackContext.Provider value={stack}>
          <StackScreenContext.Provider value={SCREEN}>
            <ActivityImportPageV2 />
          </StackScreenContext.Provider>
        </MobileStackContext.Provider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
  const input = container.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error("file input not found");
  return { input, markUnsaved };
}

beforeEach(() => {
  vi.mocked(getAccounts).mockResolvedValue(accounts);
  vi.mocked(listImportTemplates).mockResolvedValue([]);
  vi.mocked(parseStatement).mockImplementation(fakeParseStatement);
  vi.mocked(getAccountImportMapping).mockRejectedValue(new Error("no saved mapping"));
});

describe("the import wizard on a phone, back on Upload with a file", () => {
  it("keeps its screen while the chosen file is there, and asks before leaving", async () => {
    const { input, markUnsaved } = renderPage();
    expect(markUnsaved).toHaveBeenLastCalledWith(SCREEN, false);

    const file = new File(["date,symbol\n2026-01-02,AAPL\n"], "trades.csv", { type: "text/csv" });
    fireEvent.change(input, { target: { files: [file] } });
    await waitFor(() => expect(markUnsaved).toHaveBeenLastCalledWith(SCREEN, true));

    // There's no step to go back to: the header's Back asks, as Android's does
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByText("Cancel Import?")).toBeInTheDocument();
  });
});

describe("the import wizard on a phone, Back while Continue works", () => {
  it("stays on the step until the file is read, so the result can't land elsewhere", async () => {
    let finish: (drafts: never[]) => void = () => undefined;
    vi.mocked(interpretStatementDrafts).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    const { input } = renderPage();
    const file = new File(
      [
        "date,symbol,quantity,activityType,unitPrice,currency,fee,amount\n2026-03-02,AAPL,3,BUY,180.5,USD,0,\n",
      ],
      "trades.csv",
      { type: "text/csv" },
    );
    fireEvent.change(input, { target: { files: [file] } });
    fireEvent.click(await screen.findByRole("button", { name: "Configure Mapping" }));
    await screen.findByText(/Step 2 of 5/);

    fireEvent.click(await screen.findByRole("button", { name: "Review Assets" }));
    await waitFor(() => expect(interpretStatementDrafts).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));

    expect(screen.getByText(/Step 2 of 5/)).toBeInTheDocument();
    expect(screen.queryByText("Cancel Import?")).toBeNull();
    finish([]);
    expect(await screen.findByText(/Step 3 of 5/)).toBeInTheDocument();
  });
});
