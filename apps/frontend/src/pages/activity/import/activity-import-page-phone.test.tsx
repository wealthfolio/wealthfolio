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
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: true, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => true,
}));
vi.mock("@/components/account-selector", () => ({ AccountSelector: () => null }));
vi.mock("./components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));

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
