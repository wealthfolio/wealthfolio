import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { getAccounts, listImportTemplates, saveImportTemplate } from "@/adapters";
import { ImportFormat } from "@/lib/constants";
import type { Account, ImportTemplateData } from "@/lib/types";
import {
  ImportProvider,
  setMapping,
  setParsedData,
  setSelectedTemplate,
  useImportContext,
} from "../context";
import {
  createDefaultActivityMapping,
  createDefaultActivityTemplate,
} from "../utils/default-activity-template";
import { MappingStepUnified } from "./mapping-step-unified";

vi.mock("@/adapters", () => ({
  getAccounts: vi.fn(),
  listImportTemplates: vi.fn(),
  saveImportTemplate: vi.fn(),
  saveAccountImportMapping: vi.fn(),
  deleteImportTemplate: vi.fn(),
}));
vi.mock("../components/mapping-table", () => ({ MappingTable: () => null }));
vi.mock("../components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));
vi.mock("../components/template-picker", () => ({
  TemplatePicker: ({
    templates,
    onSelect,
  }: {
    templates: ImportTemplateData[];
    onSelect: (templateId: string) => void;
  }) =>
    templates.map((template) => (
      <button key={template.id} onClick={() => onSelect(template.id)}>
        Use {template.name}
      </button>
    )),
}));

const originalCrypto = globalThis.crypto;
const existingId = "legacy-user-template";
const account: Account = {
  id: "account-1",
  name: "Brokerage",
  accountType: "SECURITIES",
  currency: "USD",
  isDefault: false,
  isActive: true,
  isArchived: false,
  trackingMode: "TRANSACTIONS",
  createdAt: new Date(0),
  updatedAt: new Date(0),
};
const noAccountMappings: Record<string, string> = {};
interface SeedFile {
  headers: string[];
  rows: string[][];
}
const defaultFile: SeedFile = { headers: ["Date", "Amount"], rows: [["2026-10-01", "100"]] };

function SeedMapping({
  template,
  accountMappings = noAccountMappings,
  file = defaultFile,
}: {
  template?: ImportTemplateData;
  accountMappings?: Record<string, string>;
  file?: SeedFile;
}) {
  const { state, dispatch } = useImportContext();

  useEffect(() => {
    dispatch(
      setMapping({
        ...createDefaultActivityMapping("account-1"),
        name: "My CSV template",
        fieldMappings: { [ImportFormat.DATE]: "Date", [ImportFormat.AMOUNT]: "Amount" },
        symbolMappings: { "My symbol": "AAPL" },
        accountMappings,
      }),
    );
    dispatch(setParsedData(file.headers, file.rows));
    if (template) dispatch(setSelectedTemplate(template.id, template.scope));
  }, [accountMappings, dispatch, file, template]);

  return state.parsedRows.length > 0 ? (
    <>
      <MappingStepUnified />
      <output data-testid="selected-template">{state.selectedTemplateId}</output>
      <output data-testid="account-mappings">
        {JSON.stringify(state.mapping?.accountMappings)}
      </output>
    </>
  ) : null;
}

function renderMapping(
  template?: ImportTemplateData,
  accountMappings?: Record<string, string>,
  file?: SeedFile,
) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="account-1">
        <SeedMapping template={template} accountMappings={accountMappings} file={file} />
      </ImportProvider>
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

describe.each(["missing randomUUID", "missing crypto"])("template saving with %s", (mode) => {
  beforeEach(() => {
    vi.stubGlobal(
      "crypto",
      mode === "missing crypto"
        ? undefined
        : { getRandomValues: originalCrypto.getRandomValues.bind(originalCrypto) },
    );
    vi.mocked(getAccounts).mockResolvedValue([]);
    vi.mocked(listImportTemplates).mockResolvedValue([]);
    vi.mocked(saveImportTemplate).mockReset();
    vi.mocked(saveImportTemplate).mockImplementation(async (template) => template);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it.each([
    { selection: "empty", template: undefined },
    { selection: "system", template: createDefaultActivityTemplate() },
  ])("saves a new user template when the selection is $selection", async ({ template }) => {
    const user = renderMapping(template);
    await user.click(screen.getByRole("button", { name: "Save Template" }));

    await waitFor(() => expect(saveImportTemplate).toHaveBeenCalledTimes(1));
    const saved = vi.mocked(saveImportTemplate).mock.calls[0][0];
    expect(saved.id).toMatch(/^[A-Za-z0-9_-]{21}$/);
    expect(saved.id).not.toBe(template?.id);
    expect(saved).toMatchObject({
      name: "My CSV template",
      scope: "USER",
      fieldMappings: { [ImportFormat.DATE]: "Date", [ImportFormat.AMOUNT]: "Amount" },
      symbolMappings: { "My symbol": "AAPL" },
    });
    await waitFor(() =>
      expect(screen.getByTestId("selected-template")).toHaveTextContent(saved.id),
    );
  });

  it("preserves the selected user template ID when updating", async () => {
    const user = renderMapping({
      ...createDefaultActivityTemplate(),
      id: existingId,
      scope: "USER",
    });
    await user.click(screen.getByRole("button", { name: "Update Template" }));

    await waitFor(() => expect(saveImportTemplate).toHaveBeenCalledTimes(1));
    expect(vi.mocked(saveImportTemplate).mock.calls[0][0].id).toBe(existingId);
    expect(screen.getByTestId("selected-template")).toHaveTextContent(existingId);
  });

  it("generates a fresh ID each time Save as New is used", async () => {
    const user = renderMapping({
      ...createDefaultActivityTemplate(),
      id: existingId,
      scope: "USER",
    });
    await user.click(screen.getByRole("button", { name: "Save as New" }));

    await waitFor(() => expect(saveImportTemplate).toHaveBeenCalledTimes(1));
    const firstId = vi.mocked(saveImportTemplate).mock.calls[0][0].id;
    expect(firstId).toMatch(/^[A-Za-z0-9_-]{21}$/);
    expect(firstId).not.toBe(existingId);
    await waitFor(() => expect(screen.getByTestId("selected-template")).toHaveTextContent(firstId));

    await user.click(screen.getByRole("button", { name: "Save as New" }));
    await waitFor(() => expect(saveImportTemplate).toHaveBeenCalledTimes(2));
    const secondId = vi.mocked(saveImportTemplate).mock.calls[1][0].id;
    expect(secondId).toMatch(/^[A-Za-z0-9_-]{21}$/);
    expect(secondId).not.toBe(firstId);
    expect(secondId).not.toBe(existingId);
  });
});

// "" maps the rows that name no account: it is the account of the import a
// template was saved in, not part of the file's format.
describe("template accounts", () => {
  beforeEach(() => {
    vi.mocked(getAccounts).mockResolvedValue([]);
    vi.mocked(listImportTemplates).mockResolvedValue([]);
    vi.mocked(saveImportTemplate).mockReset();
    vi.mocked(saveImportTemplate).mockImplementation(async (template) => template);
  });

  it("saves the file's account names but not the import's account", async () => {
    const user = renderMapping(undefined, { "": "account-1", WK1: "account-1" });
    await user.click(screen.getByRole("button", { name: "Save Template" }));

    await waitFor(() => expect(saveImportTemplate).toHaveBeenCalledTimes(1));
    expect(vi.mocked(saveImportTemplate).mock.calls[0][0].accountMappings).toEqual({
      WK1: "account-1",
    });
  });

  it("imports rows without an account into the selected account when a template is picked", async () => {
    const template: ImportTemplateData = {
      ...createDefaultActivityTemplate(),
      id: "saved-on-other-account",
      name: "Broker export",
      scope: "USER",
      accountMappings: { "": "account-0", "Old broker": "account-0" },
    };
    vi.mocked(listImportTemplates).mockResolvedValue([template]);
    // This import's rows without an account were set to another account first.
    const user = renderMapping(undefined, { "": "account-2" });
    await user.click(await screen.findByRole("button", { name: "Use Broker export" }));

    await waitFor(() =>
      expect(JSON.parse(screen.getByTestId("account-mappings").textContent ?? "")).toEqual({
        "": "account-1",
        "Old broker": "account-0",
      }),
    );
  });

  it("sends the file's only account to the selected account when a template is picked", async () => {
    const template: ImportTemplateData = {
      ...createDefaultActivityTemplate(),
      id: "names-its-account",
      name: "Broker export",
      scope: "USER",
      fieldMappings: { [ImportFormat.DATE]: "Date", [ImportFormat.ACCOUNT]: "Portfolio" },
      accountMappings: {},
    };
    vi.mocked(getAccounts).mockResolvedValue([account]);
    vi.mocked(listImportTemplates).mockResolvedValue([template]);
    const user = renderMapping(undefined, undefined, {
      headers: ["Date", "Portfolio"],
      rows: [["2026-10-01", "WK1"]],
    });
    await user.click(await screen.findByRole("button", { name: "Use Broker export" }));

    await waitFor(() =>
      expect(JSON.parse(screen.getByTestId("account-mappings").textContent ?? "")).toEqual({
        WK1: "account-1",
      }),
    );
  });
});
