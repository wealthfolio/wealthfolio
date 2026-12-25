import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  getAccountImportMapping,
  linkAccountTemplate,
  listImportTemplates,
  parseStatement,
} from "@/adapters";
import type { Account, ImportTemplateData, ParseConfig } from "@/lib/types";
import { ImportType } from "@/lib/types";
import { ImportProvider, useImportContext } from "../context";
import { createDefaultActivityTemplate } from "../utils/default-activity-template";
import { UploadStep } from "./upload-step";

const { accounts } = vi.hoisted(() => ({
  accounts: [
    {
      id: "account-1",
      name: "Broker",
      accountType: "SECURITIES",
      currency: "CAD",
      isDefault: false,
      isActive: true,
      isArchived: false,
      trackingMode: "TRANSACTIONS",
      createdAt: new Date(0),
      updatedAt: new Date(0),
    },
  ] as Account[],
}));

vi.mock("@/adapters", () => ({
  parseStatement: vi.fn(),
  listImportTemplates: vi.fn(),
  getAccountImportMapping: vi.fn(),
  linkAccountTemplate: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: false }),
  useIsMobileViewport: () => false,
}));
vi.mock("@/components/account-selector", () => ({ AccountSelector: () => null }));
vi.mock("@/components/account-selector-mobile", () => ({ AccountSelectorMobile: () => null }));
vi.mock("../components/template-picker", () => ({
  TemplatePicker: ({
    templates,
    onSelect,
    onClear,
  }: {
    templates: ImportTemplateData[];
    onSelect: (id: string) => void;
    onClear: () => void;
  }) => (
    <>
      {templates.map((template) => (
        <button key={template.id} onClick={() => onSelect(template.id)}>
          Pick {template.name}
        </button>
      ))}
      <button onClick={onClear}>Clear format</button>
    </>
  ),
}));
vi.mock("../components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));

// The retired column mapping, as seeded: its mapping and parse settings must not apply.
const wealthsimpleTemplate: ImportTemplateData = {
  ...createDefaultActivityTemplate(),
  id: "system_wealthsimple",
  name: "Wealthsimple",
  scope: "SYSTEM",
  fieldMappings: { date: "transaction_date", amount: "net_cash_amount" },
  parseConfig: { skipBottomRows: 1 },
};
const userTemplate: ImportTemplateData = {
  ...createDefaultActivityTemplate(),
  id: "user-template",
  name: "My broker",
  scope: "USER",
  fieldMappings: { date: "Date", symbol: "Symbol" },
};

// The parse reports the importer for files with the export's header.
async function parse(file: File, config: ParseConfig) {
  const [headers, ...rows] = (await file.text())
    .trim()
    .split("\n")
    .map((line) => line.split(","));
  return {
    headers,
    rows,
    detectedConfig: config,
    errors: [],
    rowCount: rows.length,
    detectedImporters: headers.includes("effective_date")
      ? ["wealthsimple"]
      : headers.includes("Fees & Comm")
        ? ["schwab"]
        : [],
    ...(headers.includes("AwardId")
      ? { unsupportedStatement: { importer: "schwab", kind: "schwabEquityAwards" } }
      : {}),
  };
}

const exportFile = () =>
  new File(
    [
      "effective_date,account_id,activity_type,activity_sub_type,net_cash_amount\n2026-01-02,WK1,MoneyMovement,EFT,10\n",
    ],
    "activities-export.csv",
    { type: "text/csv" },
  );
const schwabTemplate: ImportTemplateData = {
  ...createDefaultActivityTemplate(),
  id: "system_schwab",
  name: "Charles Schwab",
  scope: "SYSTEM",
};
const equityAwardsFile = () =>
  new File(["Date,Action,Symbol,AwardId,Amount\n08/14/2026,Lapse,EMPL,,\n"], "awards.csv", {
    type: "text/csv",
  });
const schwabFile = () =>
  new File(
    [
      "Date,Action,Symbol,Description,Quantity,Price,Fees & Comm,Amount\n02/02/2026,Buy,SMPL,SAMPLE,1,1,,-1\n",
    ],
    "Individual_Transactions.csv",
    { type: "text/csv" },
  );
const otherFile = () =>
  new File(["Date,Symbol,Quantity\n2026-01-03,BBB,2\n"], "other.csv", { type: "text/csv" });

function State() {
  const { state } = useImportContext();
  return (
    <>
      <output data-testid="selected-template">{state.selectedTemplateId}</output>
      <output data-testid="field-mappings">{JSON.stringify(state.mapping?.fieldMappings)}</output>
      <output data-testid="skip-bottom">{state.parseConfig.skipBottomRows}</output>
    </>
  );
}

function renderUploadStep() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The wizard unmounts the step when it moves on; the import state stays.
  const tree = (showUpload: boolean) => (
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="account-1">
        {showUpload ? <UploadStep /> : null}
        <State />
      </ImportProvider>
    </QueryClientProvider>
  );
  const { container, rerender } = render(tree(true));
  const drop = (file: File) => {
    const dropzone = container.querySelector('input[type="file"]')?.parentElement;
    if (!dropzone) throw new Error("file dropzone not found");
    fireEvent.drop(dropzone, { dataTransfer: { files: [file] } });
  };
  drop.leaveAndReturn = () => {
    rerender(tree(false));
    rerender(tree(true));
  };
  return drop;
}

const selected = () => screen.getByTestId("selected-template").textContent;

describe("UploadStep with a built-in importer", () => {
  beforeEach(() => {
    vi.mocked(parseStatement).mockReset();
    vi.mocked(parseStatement).mockImplementation(parse);
    vi.mocked(linkAccountTemplate).mockClear();
    vi.mocked(listImportTemplates).mockResolvedValue([wealthsimpleTemplate, userTemplate]);
    vi.mocked(getAccountImportMapping).mockRejectedValue(new Error("no saved mapping"));
  });

  it("picks the importer for a file only it recognizes, without linking it", async () => {
    const drop = renderUploadStep();
    drop(exportFile());

    await waitFor(() => expect(selected()).toBe("system_wealthsimple"));
    // The importer's columns, not the retired mapping's or its footer skip.
    await waitFor(() =>
      expect(JSON.parse(screen.getByTestId("field-mappings").textContent ?? "{}")).toMatchObject({
        account: ["account_id", "account_number"],
        activityType: "activity_type",
        subtype: "activity_sub_type",
      }),
    );
    expect(screen.getByTestId("field-mappings").textContent).not.toContain("transaction_date");
    expect(screen.getByTestId("skip-bottom")).toHaveTextContent("0");
    expect(linkAccountTemplate).not.toHaveBeenCalled();
  });

  it("drops the picked importer for a next file it doesn't recognize", async () => {
    const drop = renderUploadStep();
    drop(exportFile());
    await waitFor(() => expect(selected()).toBe("system_wealthsimple"));

    drop(otherFile());

    await waitFor(() => expect(selected()).toBe(""));
    await waitFor(() =>
      expect(JSON.parse(screen.getByTestId("field-mappings").textContent ?? "{}")).toMatchObject({
        date: "Date",
        symbol: "Symbol",
      }),
    );
    expect(
      screen.queryByText("The Wealthsimple importer can't read this file"),
    ).not.toBeInTheDocument();
  });

  it("drops the picked importer for a next file after leaving the step and coming back", async () => {
    const drop = renderUploadStep();
    drop(exportFile());
    await waitFor(() => expect(selected()).toBe("system_wealthsimple"));

    drop.leaveAndReturn();
    drop(otherFile());

    await waitFor(() => expect(selected()).toBe(""));
  });

  it("keeps the user's format when an automatic pick's parse finishes after it", async () => {
    // The automatic pick's re-parse is held until the user has chosen.
    let release: (() => void) | undefined;
    let calls = 0;
    vi.mocked(parseStatement).mockImplementation((file, config) => {
      calls += 1;
      if (calls === 2) {
        return new Promise((resolve) => {
          release = () => resolve(parse(file, config));
        });
      }
      return parse(file, config);
    });
    const drop = renderUploadStep();
    drop(exportFile());
    await waitFor(() => expect(release).toBeDefined());
    expect(selected()).toBe("system_wealthsimple");

    fireEvent.click(screen.getByRole("button", { name: "Pick My broker" }));
    await waitFor(() => expect(selected()).toBe("user-template"));
    const userMapping = screen.getByTestId("field-mappings").textContent;
    await act(async () => release?.());

    expect(selected()).toBe("user-template");
    expect(screen.getByTestId("field-mappings").textContent).toBe(userMapping);
  });

  it("keeps the user's pick when the account's link arrives during its parse", async () => {
    let resolveLookup: ((mapping: { templateId: string }) => void) | undefined;
    vi.mocked(getAccountImportMapping).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveLookup = resolve as typeof resolveLookup;
        }) as ReturnType<typeof getAccountImportMapping>,
    );
    // The user's pick re-parses; its parse is held until the link has arrived.
    let release: (() => void) | undefined;
    let calls = 0;
    vi.mocked(parseStatement).mockImplementation((file, config) => {
      calls += 1;
      if (calls === 2) {
        return new Promise((resolve) => {
          release = () => resolve(parse(file, config));
        });
      }
      return parse(file, config);
    });
    const drop = renderUploadStep();
    drop(exportFile());
    await waitFor(() => expect(resolveLookup).toBeDefined());
    await waitFor(() => expect(calls).toBe(1));

    fireEvent.click(await screen.findByRole("button", { name: "Pick My broker" }));
    await waitFor(() => expect(release).toBeDefined());
    await act(async () => resolveLookup?.({ templateId: "system_wealthsimple" }));
    await act(async () => release?.());

    await waitFor(() => expect(linkAccountTemplate).toHaveBeenCalled());
    expect(selected()).toBe("user-template");
    // The link never applied: applying it would have parsed the file again.
    expect(calls).toBe(2);
    expect(linkAccountTemplate).toHaveBeenCalledWith(
      "account-1",
      "user-template",
      ImportType.ACTIVITY,
    );
    expect(linkAccountTemplate).not.toHaveBeenCalledWith(
      "account-1",
      "system_wealthsimple",
      expect.anything(),
    );
  });

  it("doesn't apply a link that arrived during the user's pick once the pick is cleared", async () => {
    let resolveLookup: ((mapping: { templateId: string }) => void) | undefined;
    vi.mocked(getAccountImportMapping).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveLookup = resolve as typeof resolveLookup;
        }) as ReturnType<typeof getAccountImportMapping>,
    );
    const drop = renderUploadStep();
    drop(exportFile());
    await waitFor(() => expect(resolveLookup).toBeDefined());

    fireEvent.click(await screen.findByRole("button", { name: "Pick My broker" }));
    await waitFor(() => expect(selected()).toBe("user-template"));
    await act(async () => resolveLookup?.({ templateId: "system_wealthsimple" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear format" }));

    await waitFor(() => expect(selected()).toBe(""));
    // Give a late link the chance to apply.
    await act(async () => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(selected()).toBe("");
  });

  it("links the account to the last of two quick picks", async () => {
    // The first pick's parse finishes after the second's.
    let release: (() => void) | undefined;
    let calls = 0;
    vi.mocked(parseStatement).mockImplementation((file, config) => {
      calls += 1;
      if (calls === 2) {
        return new Promise((resolve) => {
          release = () => resolve(parse(file, config));
        });
      }
      return parse(file, config);
    });
    const drop = renderUploadStep();
    drop(otherFile());
    await waitFor(() => expect(calls).toBe(1));

    fireEvent.click(await screen.findByRole("button", { name: "Pick Wealthsimple" }));
    await waitFor(() => expect(release).toBeDefined());
    fireEvent.click(screen.getByRole("button", { name: "Pick My broker" }));
    await waitFor(() => expect(linkAccountTemplate).toHaveBeenCalledTimes(1));
    await act(async () => release?.());

    expect(selected()).toBe("user-template");
    expect(linkAccountTemplate).toHaveBeenCalledTimes(1);
    expect(linkAccountTemplate).toHaveBeenCalledWith(
      "account-1",
      "user-template",
      ImportType.ACTIVITY,
    );
  });

  it("keeps the default mapping for another file when the account links the importer", async () => {
    vi.mocked(getAccountImportMapping).mockResolvedValue({
      templateId: "system_wealthsimple",
    } as Awaited<ReturnType<typeof getAccountImportMapping>>);
    const drop = renderUploadStep();
    drop(otherFile());

    await screen.findByText("1 row");
    await waitFor(() => expect(getAccountImportMapping).toHaveBeenCalled());
    expect(selected()).toBe("");
    expect(screen.getByTestId("skip-bottom")).toHaveTextContent("0");
    expect(screen.getByTestId("field-mappings").textContent).not.toContain("transaction_date");
  });

  it("applies the importer for a recognized file when the account links it", async () => {
    vi.mocked(getAccountImportMapping).mockResolvedValue({
      templateId: "system_wealthsimple",
    } as Awaited<ReturnType<typeof getAccountImportMapping>>);
    const drop = renderUploadStep();
    drop(exportFile());

    await waitFor(() => expect(selected()).toBe("system_wealthsimple"));
    expect(screen.getByTestId("skip-bottom")).toHaveTextContent("0");

    // The link applies to a file the importer recognizes, not to the next one.
    drop(otherFile());
    await waitFor(() => expect(selected()).toBe(""));
  });

  it("applies another linked template and offers the importer", async () => {
    vi.mocked(getAccountImportMapping).mockResolvedValue({
      templateId: "user-template",
    } as Awaited<ReturnType<typeof getAccountImportMapping>>);
    const drop = renderUploadStep();
    drop(exportFile());

    await waitFor(() => expect(selected()).toBe("user-template"));
    fireEvent.click(await screen.findByRole("button", { name: "Use the Wealthsimple importer" }));

    await waitFor(() => expect(selected()).toBe("system_wealthsimple"));
    // A pick is the user's choice, so it's linked.
    expect(linkAccountTemplate).toHaveBeenCalledWith(
      "account-1",
      "system_wealthsimple",
      ImportType.ACTIVITY,
    );
  });

  it("warns when the picked importer doesn't recognize the file", async () => {
    const drop = renderUploadStep();
    drop(otherFile());
    await screen.findByText("1 row");

    fireEvent.click(screen.getByRole("button", { name: "Pick Wealthsimple" }));

    expect(
      await screen.findByText("The Wealthsimple importer can't read this file"),
    ).toBeInTheDocument();
  });

  it("names a Schwab export the importer doesn't read, and reads it with no importer", async () => {
    vi.mocked(listImportTemplates).mockResolvedValue([schwabTemplate, userTemplate]);
    vi.mocked(getAccountImportMapping).mockResolvedValue({
      templateId: "system_schwab",
    } as Awaited<ReturnType<typeof getAccountImportMapping>>);
    const drop = renderUploadStep();
    drop(equityAwardsFile());

    expect(await screen.findByText("This is a Schwab Equity Awards export")).toBeInTheDocument();
    expect(
      screen.getByText(/The Charles Schwab importer reads only the brokerage account/),
    ).toBeInTheDocument();
    // The account's link to the importer doesn't apply to this file.
    expect(selected()).toBe("");
    expect(screen.queryByText(/isn't a Charles Schwab export/)).toBeNull();
  });

  it.each([
    ["system_wealthsimple", schwabFile, "system_schwab"],
    ["system_schwab", exportFile, "system_wealthsimple"],
  ])(
    "a link to %s doesn't hold back the importer that reads the file",
    async (linked, file, expected) => {
      vi.mocked(listImportTemplates).mockResolvedValue([
        wealthsimpleTemplate,
        schwabTemplate,
        userTemplate,
      ]);
      vi.mocked(getAccountImportMapping).mockResolvedValue({
        templateId: linked,
      } as Awaited<ReturnType<typeof getAccountImportMapping>>);
      const drop = renderUploadStep();
      drop(file());

      await waitFor(() => expect(selected()).toBe(expected));
      expect(linkAccountTemplate).not.toHaveBeenCalled();
    },
  );
});
