import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { getAccountImportMapping, listImportTemplates, parseStatement } from "@/adapters";
import { ImportFormat } from "@/lib/constants";
import { ImportType } from "@/lib/types";
import type { Account, ImportMappingData, ImportTemplateData, ParseConfig } from "@/lib/types";
import { ImportProvider, useImportContext } from "../context";
import { createDefaultActivityTemplate } from "../utils/default-activity-template";
import { UploadStep } from "./upload-step";

const { accounts, platform } = vi.hoisted(() => {
  const accounts: Account[] = [
    {
      id: "account-1",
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
  ];
  return { accounts, platform: { isMobile: false, isAndroid: false, isTauri: false } };
});

vi.mock("@/adapters", () => ({
  parseStatement: vi.fn(),
  listImportTemplates: vi.fn(),
  getAccountImportMapping: vi.fn(),
  linkAccountTemplate: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => platform,
  useIsMobileViewport: () => false,
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));
vi.mock("@/components/account-selector", () => ({ AccountSelector: () => null }));
vi.mock("@/components/account-selector-mobile", () => ({ AccountSelectorMobile: () => null }));
vi.mock("../components/template-picker", () => ({
  TemplatePicker: ({ selectedTemplateId }: { selectedTemplateId: string | null }) => (
    <span>{selectedTemplateId}</span>
  ),
}));
vi.mock("../components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));

// Models the unquoted comma, semicolon and tab fixtures: Rust detects "auto", normalizes
// escaped tabs, and reports the delimiter used in `detectedConfig`.
async function fakeParseStatement(file: File, config: ParseConfig) {
  const lines = (await file.text()).trim().split("\n");
  const requested = config.delimiter ?? "auto";
  const delimiter =
    requested === "auto"
      ? ([";", "\t"].find((value) => lines[0].includes(value)) ?? ",")
      : requested === "\\t"
        ? "\t"
        : requested;
  const [headers, ...rows] = lines.map((line) => line.split(delimiter));
  return {
    headers,
    rows,
    detectedConfig: { ...config, delimiter },
    errors: [],
    rowCount: rows.length,
  };
}

const semicolonFile = () =>
  new File(["Date;Symbol;Quantity\n2026-01-02;AAA;1\n"], "semicolon.csv", { type: "text/csv" });
const commaFile = () =>
  new File(["Date,Symbol,Quantity\n2026-01-03,BBB,2\n2026-01-04,CCC,3\n"], "comma.csv", {
    type: "text/csv",
  });
const tabFile = () =>
  new File(["Date\tSymbol\tQuantity\n2026-01-03\tBBB\t2\n2026-01-04\tCCC\t3\n"], "tab.csv", {
    type: "text/csv",
  });

// The statement accounts the wizard keeps from the last parse.
function StatementAccountsProbe() {
  const { state } = useImportContext();
  return (
    <>
      <output data-testid="statement-accounts">{JSON.stringify(state.statementAccounts)}</output>
      <output data-testid="mapping">{JSON.stringify(state.mapping)}</output>
    </>
  );
}

function renderUploadStep() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container } = render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="account-1">
        <UploadStep />
        <StatementAccountsProbe />
      </ImportProvider>
    </QueryClientProvider>,
  );
  const input = container.querySelector<HTMLInputElement>('input[type="file"]');
  const dropzone = input?.parentElement;
  if (!input || !dropzone) throw new Error("file dropzone not found");
  return {
    input,
    drop: (file: File) => fireEvent.drop(dropzone, { dataTransfer: { files: [file] } }),
  };
}

const previewHeaders = () =>
  screen
    .queryAllByRole("columnheader")
    .map((th) => th.textContent)
    .filter((text) => text !== "#");

const savedMapping = (templateId?: string): ImportMappingData => ({
  accountId: "account-1",
  importType: ImportType.ACTIVITY,
  templateId,
  name: "",
  fieldMappings: {},
  activityMappings: {},
  symbolMappings: {},
  accountMappings: {},
});

const delimiterParsedWith = (file: File) =>
  vi.mocked(parseStatement).mock.calls.find(([parsed]) => parsed === file)?.[1].delimiter;

beforeEach(() => {
  Object.assign(platform, { isMobile: false, isAndroid: false, isTauri: false });
  vi.mocked(toast.error).mockClear();
  vi.mocked(parseStatement).mockReset();
  vi.mocked(parseStatement).mockImplementation(fakeParseStatement);
  vi.mocked(listImportTemplates).mockResolvedValue([]);
  vi.mocked(getAccountImportMapping).mockResolvedValue(savedMapping());
});

describe("UploadStep file picker", () => {
  it("rejects other extensions and previews a CSV with a generic MIME type on Android", async () => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();
    expect(input).not.toHaveAttribute("accept");

    const incompatible = new File(["not CSV"], "statement.pdf", { type: "application/pdf" });
    fireEvent.change(input, { target: { files: [incompatible] } });
    expect(toast.error).toHaveBeenCalledWith("CSV, Excel (.xlsx), OFX or QFX");
    expect(parseStatement).not.toHaveBeenCalled();

    const csv = new File([commaFile()], "statement.CSV", { type: "application/octet-stream" });
    fireEvent.change(input, { target: { files: [csv] } });
    await screen.findByText("2 rows");
    expect(parseStatement).toHaveBeenCalledWith(csv, expect.anything());
  });

  it("passes an Excel workbook with a generic MIME type to the parser on Android", async () => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();

    const workbook = new File(["PK"], "statement.XLSX", { type: "application/octet-stream" });
    fireEvent.change(input, { target: { files: [workbook] } });
    expect(toast.error).not.toHaveBeenCalled();
    await waitFor(() => expect(parseStatement).toHaveBeenCalledWith(workbook, expect.anything()));
  });

  it("previews a workbook reported as Excel without an .xlsx name in the Android app", async () => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();
    const workbook = new File([commaFile()], "statement", {
      type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    });
    fireEvent.change(input, { target: { files: [workbook] } });
    await screen.findByText("2 rows");
    expect(toast.error).not.toHaveBeenCalled();
    expect(parseStatement).toHaveBeenCalledWith(workbook, expect.anything());
    // Its bytes aren't text, so only the parsed rows are offered.
    expect(screen.queryByRole("tab", { name: "Raw File" })).toBeNull();
  });

  it.each([
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.ms-excel",
  ])("keeps the Raw File tab for a .CSV reported as %s in the Android app", async (type) => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();
    const csv = new File([commaFile()], "statement.CSV", { type });
    fireEvent.change(input, { target: { files: [csv] } });
    await screen.findByText("2 rows");
    expect(toast.error).not.toHaveBeenCalled();
    expect(parseStatement).toHaveBeenCalledWith(csv, expect.anything());
    expect(screen.getByRole("tab", { name: "Raw File" })).toBeInTheDocument();
  });

  it.each([
    { name: "Android browser", isMobile: true, isAndroid: true, isTauri: false },
    { name: "iOS app", isMobile: true, isAndroid: false, isTauri: true },
    { name: "desktop app", isMobile: false, isAndroid: false, isTauri: true },
  ])("keeps the CSV, Excel and OFX picker filter in the $name", (runtime) => {
    Object.assign(platform, runtime);
    const { input } = renderUploadStep();
    expect(input).toHaveAttribute(
      "accept",
      ".csv,text/csv,.xlsx,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,.ofx,.qfx,application/x-ofx,application/ofx,application/vnd.intu.qfx,application/x-qfx",
    );
  });

  it.each([
    { name: "statement.QFX", type: "application/octet-stream" },
    { name: "statement", type: "application/x-ofx" },
    { name: "download", type: "application/vnd.intu.qfx" },
  ])("takes an OFX statement named $name of type $type on Android", async (picked) => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();
    const ofx = new File(["OFXHEADER:100"], picked.name, { type: picked.type });
    fireEvent.change(input, { target: { files: [ofx] } });
    await waitFor(() => expect(parseStatement).toHaveBeenCalledWith(ofx, expect.anything()));
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("says why a file can't be imported", async () => {
    vi.mocked(parseStatement).mockRejectedValue(
      new Error("This OFX file contains an investment statement."),
    );
    const { drop } = renderUploadStep();
    drop(new File(["OFXHEADER:100"], "brokerage.ofx"));
    expect(
      await screen.findByText("This OFX file contains an investment statement."),
    ).toBeInTheDocument();
  });

  it("shows an OFX statement without templates or parse settings", async () => {
    const statementAccounts = [{ reference: "000123456789", transactionCount: 1 }];
    vi.mocked(parseStatement).mockImplementation(async (_file, config) => ({
      headers: ["ACCTID", "DTPOSTED", "TRNAMT"],
      rows: [["000123456789", "20260105", "2500.00"]],
      detectedConfig: config,
      errors: [],
      rowCount: 1,
      format: "ofx",
      statementAccounts,
    }));
    const { drop } = renderUploadStep();
    expect(screen.getByText("Select Format")).toBeInTheDocument();
    drop(new File(["OFXHEADER:100"], "statement.ofx"));
    await screen.findByText("OFX statement");
    expect(screen.queryByText("Select Format")).not.toBeInTheDocument();
    expect(screen.getByText("Statement Preview")).toBeInTheDocument();
    expect(JSON.parse(screen.getByTestId("statement-accounts").textContent ?? "")).toEqual(
      statementAccounts,
    );
  });

  it("keeps an OFX statement when a template's parse replaces the upload's", async () => {
    const statementAccounts = [{ reference: "000123456789", transactionCount: 1 }];
    const ofxResult = (config: ParseConfig) => ({
      headers: ["ACCTID", "DTPOSTED", "TRNAMT"],
      rows: [["000123456789", "20260105", "2500.00"]],
      detectedConfig: config,
      errors: [],
      rowCount: 1,
      format: "ofx" as const,
      statementAccounts,
    });
    // The account's linked template loads only after the file is dropped.
    let loadTemplates: (templates: ImportTemplateData[]) => void = () => undefined;
    vi.mocked(listImportTemplates).mockReturnValue(
      new Promise((resolve) => {
        loadTemplates = resolve;
      }),
    );
    vi.mocked(getAccountImportMapping).mockResolvedValue(savedMapping("linked-template"));
    // The upload's own parse is still running when the template parses again.
    let finishUpload: () => void = () => undefined;
    vi.mocked(parseStatement)
      .mockImplementationOnce(
        (_file, config) =>
          new Promise((resolve) => {
            finishUpload = () => resolve(ofxResult(config));
          }),
      )
      .mockImplementation(async (_file, config) => ofxResult(config));

    const { drop } = renderUploadStep();
    drop(new File(["OFXHEADER:100"], "statement.ofx"));
    await waitFor(() => expect(parseStatement).toHaveBeenCalledTimes(1));
    loadTemplates([
      { ...createDefaultActivityTemplate(), id: "linked-template", name: "Bank", scope: "USER" },
    ]);
    await waitFor(() => expect(parseStatement).toHaveBeenCalledTimes(2));
    finishUpload();

    expect(await screen.findByText("OFX statement")).toBeInTheDocument();
    expect(screen.queryByText("Select Format")).not.toBeInTheDocument();
    expect(JSON.parse(screen.getByTestId("statement-accounts").textContent ?? "")).toEqual(
      statementAccounts,
    );
  });

  it("previews a dropped tab-separated file, whatever its name", async () => {
    const { drop } = renderUploadStep();
    const tsv = new File([await tabFile().text()], "statement.tsv", {
      type: "text/tab-separated-values",
    });
    drop(tsv);
    await screen.findByText("2 rows");
    expect(previewHeaders()).toEqual(["Date", "Symbol", "Quantity"]);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("previews a text/csv file without a .csv name in the Android app", async () => {
    Object.assign(platform, { isMobile: true, isAndroid: true, isTauri: true });
    const { input } = renderUploadStep();
    const csv = new File([commaFile()], "statement", { type: "text/csv" });
    fireEvent.change(input, { target: { files: [csv] } });
    await screen.findByText("2 rows");
    expect(toast.error).not.toHaveBeenCalled();
  });
});

describe("UploadStep delimiter for a second file", () => {
  it.each([
    { flow: "after removing the first file", removeFirst: true },
    { flow: "when dropped over the first file", removeFirst: false },
  ])("auto-detects the delimiter of a second file $flow", async ({ removeFirst }) => {
    const { drop } = renderUploadStep();

    drop(semicolonFile());
    await screen.findByText("1 row");
    expect(previewHeaders()).toEqual(["Date", "Symbol", "Quantity"]);

    if (removeFirst) {
      fireEvent.click(screen.getByRole("button", { name: "Remove File" }));
      await waitFor(() => expect(screen.queryByText("1 row")).toBeNull());
    }

    const second = commaFile();
    drop(second);
    await screen.findByText("2 rows");

    expect(delimiterParsedWith(second)).toBe("auto");
    expect(previewHeaders()).toEqual(["Date", "Symbol", "Quantity"]);
  });

  it.each([
    {
      name: "semicolon",
      delimiter: ";",
      label: "Semicolon",
      file: commaFile,
      headers: ["Date,Symbol,Quantity"],
    },
    {
      name: "escaped tab",
      delimiter: "\\t",
      label: "Tab",
      file: tabFile,
      headers: ["Date", "Symbol", "Quantity"],
    },
    {
      name: "legacy real tab",
      delimiter: "\t",
      label: "Tab",
      file: tabFile,
      headers: ["Date", "Symbol", "Quantity"],
    },
  ])("keeps a template's $name delimiter for the next file", async (testCase) => {
    const { delimiter, label, file, headers } = testCase;
    const template: ImportTemplateData = {
      ...createDefaultActivityTemplate(),
      id: "explicit-delimiter-template",
      name: "Explicit delimiter broker",
      scope: "USER",
      parseConfig: { delimiter },
    };
    vi.mocked(listImportTemplates).mockResolvedValue([template]);
    vi.mocked(getAccountImportMapping).mockResolvedValue(savedMapping(template.id));
    const { drop } = renderUploadStep();
    await screen.findByText(template.id);

    const second = file();
    drop(second);
    await screen.findByText("2 rows");

    expect(delimiterParsedWith(second)).toBe(delimiter);
    expect(screen.getAllByText(`Delimiter: ${label}`).length).toBeGreaterThan(0);
    expect(previewHeaders()).toEqual(headers);
  });
});

describe("UploadStep linked template", () => {
  // Saved during an import into another account, where "" held that import's account.
  const template: ImportTemplateData = {
    ...createDefaultActivityTemplate(),
    id: "saved-on-other-account",
    name: "Portfolio Performance",
    scope: "USER",
    fieldMappings: {
      [ImportFormat.DATE]: "Date",
      [ImportFormat.SYMBOL]: "Symbol",
      [ImportFormat.UNIT_PRICE]: "Quote",
    },
    accountMappings: { "": "account-0", "Old broker": "account-0" },
  };

  async function applyBeforeFile() {
    vi.mocked(listImportTemplates).mockResolvedValue([template]);
    vi.mocked(getAccountImportMapping).mockResolvedValue(savedMapping(template.id));
    const { drop } = renderUploadStep();
    await screen.findByText(template.id);
    drop(new File(["Date,Symbol,Quote\n2026-01-02,AAA,10\n"], "export.csv", { type: "text/csv" }));
    await screen.findByText("1 row");
    return JSON.parse(screen.getByTestId("mapping").textContent ?? "") as ImportMappingData;
  }

  it("keeps its columns when applied before the file is dropped", async () => {
    expect((await applyBeforeFile()).fieldMappings).toMatchObject(template.fieldMappings);
  });

  it("leaves out the account of the import it was saved in", async () => {
    expect((await applyBeforeFile()).accountMappings).toEqual({ "Old broker": "account-0" });
  });
});
