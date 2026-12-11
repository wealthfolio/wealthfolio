import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { getAccounts, listImportTemplates } from "@/adapters";
import { ActivityType, ImportFormat } from "@/lib/constants";
import { ImportProvider, setMapping, setParsedData, setStep, useImportContext } from "../context";
import { createDefaultActivityMapping } from "../utils/default-activity-template";
import { MappingStepUnified } from "./mapping-step-unified";

vi.mock("@/adapters", () => ({
  getAccounts: vi.fn(),
  listImportTemplates: vi.fn(),
  saveImportTemplate: vi.fn(),
  saveAccountImportMapping: vi.fn(),
  deleteImportTemplate: vi.fn(),
  parseStatement: vi.fn(),
  // The template menu's haptics ask which platform this is
  isTauri: false,
  isWeb: true,
  getPlatform: vi.fn(),
}));
vi.mock("@/components/account-selector", () => ({
  AccountSelector: () => <div data-testid="account-selector" />,
}));
vi.mock("@/components/ticker-search", () => ({
  default: () => <input placeholder="Map symbol" />,
}));
vi.mock("../components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));
vi.mock("../components/template-picker", () => ({ TemplatePicker: () => null }));

const headers = ["Date", "Action", "Ticker", "Shares", "Price"];
const rows = [
  ["2026-10-01", "BUY", "AAPL", "10", "180.5"],
  ["2026-10-02", "BONUS UNITS", "MSFT", "5", "410"],
  ["2026-10-03", "BUY", "NVDA", "2", "120"],
  ["2026-10-04", "BUY", "AMZN", "1", "190"],
];

function Harness() {
  const { state, dispatch } = useImportContext();

  useEffect(() => {
    dispatch(
      setMapping({
        ...createDefaultActivityMapping("account-1"),
        // Quantity is left for the user to map
        fieldMappings: {
          // A fallback list: the file has only its second column
          [ImportFormat.DATE]: ["Trade Date", "Date"],
          [ImportFormat.ACTIVITY_TYPE]: "Action",
          [ImportFormat.SYMBOL]: "Ticker",
          [ImportFormat.UNIT_PRICE]: "Price",
        },
        activityMappings: { [ActivityType.BUY]: ["BUY"] },
      }),
    );
    dispatch(setParsedData(headers, rows));
    dispatch(setStep("mapping"));
  }, [dispatch]);

  return state.parsedRows.length > 0 ? (
    <>
      <MappingStepUnified />
      <output data-testid="quantity-column">
        {String(state.mapping?.fieldMappings[ImportFormat.QUANTITY] ?? "")}
      </output>
    </>
  ) : null;
}

function renderPhoneMapping() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId="account-1">
        <Harness />
      </ImportProvider>
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

function fieldRow(label: string) {
  return screen.getByRole("button", { name: new RegExp(`^${label}`) });
}

// Sheets and command lists make these slower than a plain render on shared CI runners
describe("the mapping step on a phone", { timeout: 15_000 }, () => {
  const innerWidth = window.innerWidth;

  beforeEach(() => {
    Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    vi.mocked(getAccounts).mockResolvedValue([]);
    vi.mocked(listImportTemplates).mockResolvedValue([]);
    // The pickers' command lists need these, which jsdom lacks
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(() => {
    Object.defineProperty(window, "innerWidth", { value: innerWidth, configurable: true });
    vi.unstubAllGlobals();
  });

  it("lists the required fields by label, with the column each reads and its values", async () => {
    renderPhoneMapping();

    const activityType = await screen.findByRole("button", { name: /^Activity type(?!s)/ });
    expect(activityType).toHaveTextContent("Activity typeActionBUY · BONUS UNITS");
    expect(fieldRow("Date")).toHaveTextContent("Date2026-10-01 · 2026-10-02 · 2026-10-03");
    expect(fieldRow("Quantity")).toHaveTextContent("QuantityNot matched · choose a column");
    // Raw field keys and the desktop table are not shown
    expect(screen.queryByText(ImportFormat.ACTIVITY_TYPE)).not.toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("names what is missing in the blocker line", async () => {
    renderPhoneMapping();

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "To continue, map Quantity and choose a type for “BONUS UNITS”.",
    );
  });

  it("maps a field to the column chosen in its picker", async () => {
    const user = renderPhoneMapping();

    await user.click(await screen.findByRole("button", { name: /^Quantity/ }));
    const picker = await screen.findByRole("dialog", { name: "Quantity" });
    // A column another field reads stays listed, named as used
    expect(within(picker).getByRole("option", { name: /^Ticker/ })).toHaveTextContent(
      "Used by Symbol",
    );
    await user.click(within(picker).getByRole("option", { name: /^Shares/ }));

    expect(screen.getByTestId("quantity-column")).toHaveTextContent("Shares");
    expect(screen.queryByRole("dialog", { name: "Quantity" })).not.toBeInTheDocument();
    expect(fieldRow("Quantity")).toHaveTextContent("QuantityShares10 · 5 · 2");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "To continue, choose a type for “BONUS UNITS”.",
    );
  });

  it("maps a file's activity type value on the values screen", async () => {
    const user = renderPhoneMapping();

    await user.click(await screen.findByRole("button", { name: /^Activity types/ }));
    const sheet = await screen.findByRole("dialog", { name: "Activity types" });
    const bonus = within(sheet).getByRole("combobox", { name: "BONUS UNITS" });
    expect(bonus).toHaveTextContent("Choose");

    await user.click(bonus);
    const screenDialog = await screen.findByRole("dialog", { name: "BONUS UNITS" });
    await user.click(within(screenDialog).getByRole("option", { name: "Dividend" }));

    expect(within(sheet).getByRole("combobox", { name: "BONUS UNITS" })).toHaveTextContent(
      "Dividend",
    );
    // A value that needed a choice stays where it was, so the next tap hits the row it aims at
    expect(
      within(sheet)
        .getAllByRole("combobox")
        .map((row) => row.ariaLabel),
    ).toEqual(["BONUS UNITS", "BUY"]);
    // The screen closed on the choice; closing the sheet shows the step again
    expect(screen.queryByRole("dialog", { name: "BONUS UNITS" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Activity types" })).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("alert")).toHaveTextContent("To continue, map Quantity.");
  });
});
