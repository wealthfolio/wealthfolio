import type { HealthIssue } from "@/lib/types";
import { act, render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import React from "react";
import i18n from "i18next";
import frHealth from "@/i18n/locales/fr/health.json";
import arHealth from "@/i18n/locales/ar/health.json";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { IssueDetailSheet } from "./issue-detail-sheet";

const diagnosticMeta = {
  fingerprint: "diagnostic-fingerprint",
  domain: "performanceInputs" as const,
  level: "source" as const,
  severity: "WARNING" as const,
  entities: [],
};

vi.mock("@wealthfolio/ui", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@wealthfolio/ui")>()),
  // Opens a minimal confirm dialog when its trigger is clicked.
  ActionConfirm: function MockActionConfirm({
    button,
    confirmTitle,
    confirmMessage,
    confirmButtonText,
    handleConfirm,
  }: {
    button: React.ReactNode;
    confirmTitle: string;
    confirmMessage: React.ReactNode;
    confirmButtonText?: string;
    handleConfirm: () => void;
  }) {
    const [open, setOpen] = React.useState(false);
    return (
      <>
        <span onClickCapture={() => setOpen(true)}>{button}</span>
        {open && (
          <div role="dialog" aria-label={confirmTitle}>
            {confirmMessage}
            <button type="button" onClick={handleConfirm}>
              {confirmButtonText}
            </button>
          </div>
        )}
      </>
    );
  },
  Badge: ({ children }: { children: React.ReactNode }) => <span>{children}</span>,
  Button: ({
    children,
    asChild,
    ...props
  }: {
    children: React.ReactNode;
    asChild?: boolean;
    [key: string]: unknown;
  }) => {
    if (asChild && React.isValidElement(children)) {
      return React.cloneElement(children, props);
    }
    return (
      <button type="button" {...props}>
        {children}
      </button>
    );
  },
  Icons: {
    ArrowRight: () => <span>ArrowRight</span>,
    ChevronRight: () => <span>ChevronRight</span>,
    EyeOff: () => <span>EyeOff</span>,
    Spinner: () => <span>Spinner</span>,
    Wand2: () => <span>Wand2</span>,
  },
  ScrollArea: ({ children, className }: { children: React.ReactNode; className?: string }) => (
    <div data-testid="scroll-area" className={className}>
      {children}
    </div>
  ),
  Sheet: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
  SheetContent: ({ children, className }: { children: React.ReactNode; className?: string }) => (
    <div data-testid="sheet-content" className={className}>
      {children}
    </div>
  ),
  SheetHeader: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
  SheetTitle: ({ children }: { children: React.ReactNode }) => <h2>{children}</h2>,
}));

const baseIssue: HealthIssue = {
  id: "timezone_missing:abc123",
  severity: "WARNING",
  category: "SETTINGS_CONFIGURATION",
  title: "Timezone not configured",
  message: "Set your timezone in General settings to ensure dates match your locale.",
  affectedCount: 1,
  dataHash: "abc123",
  timestamp: "2026-03-01T00:00:00Z",
  navigateAction: {
    route: "/settings/general",
    label: "Open General Settings",
  },
};

const noop = () => undefined;

function renderIssueSheet(issue: HealthIssue) {
  render(
    <MemoryRouter initialEntries={["/health"]}>
      <Routes>
        <Route
          path="/health"
          element={
            <IssueDetailSheet
              issue={issue}
              open={true}
              onOpenChange={noop}
              onDismiss={noop}
              onFix={noop}
              onRunFixAction={noop}
              isDismissed={false}
              onRestore={() => undefined}
              isRestoring={false}
              isDismissing={false}
              isFixing={false}
            />
          }
        />
        <Route path="/settings/general" element={<div>General Settings Page</div>} />
      </Routes>
    </MemoryRouter>,
  );
}

describe("IssueDetailSheet", () => {
  it("shows timezone-specific category and copy for timezone issues", () => {
    renderIssueSheet(baseIssue);

    expect(screen.getAllByText("Timezone Settings").length).toBeGreaterThan(0);
    expect(screen.getByText(/Your app timezone is not configured/i)).toBeInTheDocument();
  });

  it("navigates with router link for General Settings action", async () => {
    const user = userEvent.setup();
    renderIssueSheet(baseIssue);

    await user.click(screen.getByRole("link", { name: /Open General Settings/i }));

    expect(screen.getByText("General Settings Page")).toBeInTheDocument();
  });

  it("keeps long issue details inside the scrollable body", () => {
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      title: "9 transfers need matching or confirmation",
      message: "Some transfers are missing the other side of the move.",
      affectedCount: 9,
      affectedItems: Array.from({ length: 9 }, (_, index) => ({
        id: `transfer-${index}`,
        name: `Transfer ${index + 1} needs review`,
      })),
      details: Array.from(
        { length: 9 },
        (_, index) =>
          `Transfer ${index + 1} needs review\nMatch this with the other side of the transfer, or mark it external if money entered or left your portfolio.`,
      ).join("\n\n"),
    });

    const scrollArea = screen.getByTestId("scroll-area");

    expect(scrollArea).toHaveClass("min-h-0", "flex-1");
    expect(scrollArea).toContainElement(screen.getByText("Details"));
    expect(scrollArea).toContainElement(screen.getByText("About this issue"));
    expect(scrollArea).not.toContainElement(
      screen.getByRole("link", { name: /Open General Settings/i }),
    );
  });

  it("uses a wider responsive sheet for dense issue details", () => {
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      title: "7 transfers need matching or confirmation",
      affectedCount: 7,
    });

    expect(screen.getByTestId("sheet-content")).toHaveClass("sm:max-w-xl", "lg:max-w-2xl");
  });

  it("highlights individual detail entries and date lines", () => {
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      title: "2 transfer dates need review",
      details: "Personal\nDate: 2023-02-20\n\nPersonal\nDate: 2025-03-02",
    });

    expect(screen.getByText("Date: 2023-02-20")).toHaveClass("font-mono", "tabular-nums");
    expect(screen.getByText("Date: 2025-03-02")).toHaveClass("font-mono", "tabular-nums");
  });

  it("keeps legacy details visible for fallback diagnostics", () => {
    const message =
      "One or more accounts show a negative total value in their history. This is usually caused by missing buy transactions. Review your activities to fix this.";
    renderIssueSheet({
      ...baseIssue,
      id: "negative_account_balance:abc123",
      category: "DATA_CONSISTENCY",
      title: "Account has negative portfolio balance",
      message,
      details:
        "TFSA\nFirst went negative on 2026-06-01.\nCash: -100.00 CAD | Investments: 50.00 CAD\nLikely missing Transfer In or deposit before a buy transaction.",
      diagnostics: [
        {
          ...diagnosticMeta,
          fingerprint: "fallback",
          domain: "ledger",
          code: "NEGATIVE_ACCOUNT_BALANCE",
          title: "Account has negative portfolio balance",
          explanation: message,
          evidence: [{ label: "Item", value: "TFSA" }],
          actions: [],
        },
      ],
    });

    expect(screen.getByText("Details")).toBeInTheDocument();
    expect(screen.getByText("First went negative on 2026-06-01.")).toBeInTheDocument();
    expect(screen.getByText(/Likely missing Transfer In/i)).toBeInTheDocument();
  });

  it("wraps a long evidence row so its whole text can be read", () => {
    const label = "QDE · Jul 16, 2026 · X4 early expiry → QDE260717C00100000 × 2 contracts";
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      diagnostics: [
        {
          ...diagnosticMeta,
          code: "OPTION_EXPIRY_WITHOUT_CONTRACT",
          title: "Expiries to link",
          explanation: "Each row shows the contract the expiry moves to.",
          evidence: [{ label: "Item", value: label }],
          actions: [],
        },
      ],
    });

    expect(screen.getByText(label)).not.toHaveClass("truncate");
  });

  it("breaks a long unbroken evidence value inside its row", () => {
    const value = "QDE260717C00100000QDE260717C00100000QDE260717C00100000";
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      diagnostics: [
        {
          ...diagnosticMeta,
          code: "OPTION_EXPIRY_WITHOUT_CONTRACT",
          title: "Expiries to link",
          explanation: "Each row shows the contract the expiry moves to.",
          entities: [{ id: "expiry-1", kind: value, label: "Expiry" }],
          evidence: [],
          actions: [],
        },
      ],
    });

    expect(screen.getByText(value)).toHaveClass("min-w-0", "break-words");
  });

  it("serializes filtered activity navigation query params", () => {
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      title: "2 transfer dates need review",
      navigateAction: {
        route: "/activities",
        label: "Review Transactions",
        query: {
          account: "acc-personal",
          types: "TRANSFER_IN,TRANSFER_OUT",
          from: "2023-02-20",
          to: "2025-03-02",
          q: "InternalSecurityTransfer",
        },
      },
    });

    const href = screen.getByRole("link", { name: /Review Transactions/i }).getAttribute("href");
    const url = new URL(href ?? "", "http://localhost");

    expect(url.pathname).toBe("/activities");
    expect(url.searchParams.get("account")).toBe("acc-personal");
    expect(url.searchParams.get("types")).toBe("TRANSFER_IN,TRANSFER_OUT");
    expect(url.searchParams.get("from")).toBe("2023-02-20");
    expect(url.searchParams.get("to")).toBe("2025-03-02");
    expect(url.searchParams.get("q")).toBe("InternalSecurityTransfer");
  });

  it("links date detail cards to the exact activity date", () => {
    renderIssueSheet({
      ...baseIssue,
      category: "DATA_CONSISTENCY",
      title: "2 transfer dates need review",
      details: "Personal\nDate: 2023-02-20\n\nPersonal\nDate: 2025-03-02",
      navigateAction: {
        route: "/activities",
        label: "Review Transactions",
        query: {
          account: "acc-personal",
          types: "TRANSFER_IN,TRANSFER_OUT",
          from: "2023-02-20",
          to: "2025-03-02",
          q: "InternalSecurityTransfer",
        },
      },
    });

    const firstDetailLink = screen.getByText("Date: 2023-02-20").closest("a");
    const secondDetailLink = screen.getByText("Date: 2025-03-02").closest("a");
    const firstUrl = new URL(firstDetailLink?.getAttribute("href") ?? "", "http://localhost");
    const secondUrl = new URL(secondDetailLink?.getAttribute("href") ?? "", "http://localhost");

    expect(firstUrl.pathname).toBe("/activities");
    expect(firstUrl.searchParams.get("from")).toBe("2023-02-20");
    expect(firstUrl.searchParams.get("to")).toBe("2023-02-20");
    expect(firstUrl.searchParams.get("q")).toBe("InternalSecurityTransfer");
    expect(secondUrl.pathname).toBe("/activities");
    expect(secondUrl.searchParams.get("from")).toBe("2025-03-02");
    expect(secondUrl.searchParams.get("to")).toBe("2025-03-02");
    expect(secondUrl.searchParams.get("account")).toBe("acc-personal");
  });

  const diagnosticIssue: HealthIssue = {
    ...baseIssue,
    id: "incomplete_valuation_value:xyz",
    category: "DATA_CONSISTENCY",
    title: "55 prices or values are missing",
    message: "Some holdings are missing a market price, manual value, or exchange rate.",
    navigateAction: { route: "/activities", label: "Review Transactions" },
    details: "Trade Republic\nDate: 2025-11-05",
    diagnostics: [
      {
        ...diagnosticMeta,
        code: "INCOMPLETE_BASIS_ACTIVITY",
        title: "Missing purchase price",
        explanation: "This buy has no price, so its cost can't be calculated.",
        evidence: [
          { label: "Asset", value: "CGX — Cineplex Inc.", route: "/holdings/asset_cgx" },
          { label: "Trade date", value: "2020-06-22" },
        ],
        actions: [
          {
            primary: true,
            kind: "navigate",
            route: "/activities",
            query: { activity: "buy-1", healthContext: "activity" },
            label: "Review Transaction",
          },
          {
            primary: false,
            kind: "fix",
            id: "rebuild_account_history",
            label: "Rebuild History",
            payload: ["acc-1"],
          },
        ],
      },
    ],
  };

  it("fills the primary diagnostic link beside an outline fix button", () => {
    renderIssueSheet(diagnosticIssue);

    expect(screen.getByRole("link", { name: /Review Transaction/i })).toHaveClass("bg-primary");
    expect(screen.getByRole("button", { name: /Rebuild History/i })).toHaveAttribute(
      "variant",
      "outline",
    );
  });

  it("keeps a secondary diagnostic link outlined", () => {
    renderIssueSheet({
      ...baseIssue,
      id: "classification:legacy_migration:hash",
      category: "CLASSIFICATION",
      title: "Legacy classification data",
      message: "Some assets still use legacy classifications.",
      diagnostics: [
        {
          ...diagnosticMeta,
          domain: "classification",
          code: "LEGACY_CLASSIFICATION_MIGRATION",
          title: "Legacy classification data",
          explanation: "Migrate assets to the taxonomy system.",
          evidence: [],
          actions: [
            {
              primary: true,
              kind: "fix",
              id: "migrate_legacy_classifications",
              label: "Migrate Classifications",
              payload: null,
            },
            {
              primary: false,
              kind: "navigate",
              route: "/settings/taxonomies",
              query: { healthContext: "classification" },
              label: "Review Classifications",
            },
          ],
        },
      ],
    });

    expect(screen.getByRole("link", { name: /View Classifications/i })).toHaveClass(
      "bg-(--button-outline-bg)",
    );
  });

  it("shows the date range of a diagnostic that covers several dates", () => {
    const [diagnostic] = diagnosticIssue.diagnostics ?? [];
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={{
            ...diagnosticIssue,
            diagnostics: [
              {
                ...diagnostic,
                code: "INCOMPLETE_BASIS_SNAPSHOT",
                title: "Missing cost basis",
                evidence: [
                  { label: "Asset", value: "FUND — Some Fund", route: "/holdings/asset_fund" },
                  { label: "Date", value: "2026-06-01" },
                ],
                date: "2026-06-01",
                dateRange: { start: "2026-06-01", end: "2026-06-15" },
              },
              {
                ...diagnostic,
                fingerprint: "single-date",
                code: "INCOMPLETE_BASIS_SNAPSHOT",
                title: "Missing cost basis",
                evidence: [
                  { label: "Asset", value: "ONCE — Other Fund", route: "/holdings/asset_once" },
                  { label: "Date", value: "2026-06-08" },
                ],
                date: "2026-06-08",
              },
              {
                ...diagnostic,
                fingerprint: "span-without-date-row",
                code: "INCOMPLETE_BASIS_SNAPSHOT",
                title: "Missing cost basis",
                evidence: [
                  { label: "Asset", value: "BARE — No Date Row", route: "/holdings/asset_bare" },
                ],
                date: "2026-07-01",
                dateRange: { start: "2026-07-01", end: "2026-07-20" },
              },
            ],
          }}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={noop}
          isDismissed={false}
          onRestore={noop}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );

    expect(screen.getByText("FUND — Some Fund")).toBeInTheDocument();
    expect(screen.getByText("2026-06-01 – 2026-06-15")).toBeInTheDocument();
    // A diagnostic with one date keeps showing that date.
    expect(screen.getByText("2026-06-08")).toBeInTheDocument();
    // The span does not depend on the evidence carrying a date row.
    expect(screen.getByText("2026-07-01 – 2026-07-20")).toBeInTheDocument();
  });

  it("renders a compact root cause with one deep-linked row per item, no technical labels", () => {
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={diagnosticIssue}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={noop}
          isDismissed={false}
          onRestore={() => undefined}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );

    // Root cause is shown once; the item row shows the asset + trade date.
    expect(screen.getByText("Missing purchase price")).toBeInTheDocument();
    expect(screen.getByText(/no price/i)).toBeInTheDocument();
    expect(screen.getByText("CGX — Cineplex Inc.")).toBeInTheDocument();
    expect(screen.getByText("2020-06-22")).toBeInTheDocument();
    // No technical code, no section headers, no legacy details.
    expect(screen.queryByText("INCOMPLETE_BASIS_ACTIVITY")).not.toBeInTheDocument();
    expect(screen.queryByText("Root cause")).not.toBeInTheDocument();
    expect(screen.queryByText("Details")).not.toBeInTheDocument();
    // Secondary actions remain available.
    expect(screen.getByRole("button", { name: /Rebuild History/i })).toBeInTheDocument();
    // The whole row links to the exact activity.
    const row = screen.getByText("CGX — Cineplex Inc.").closest("a");
    const url = new URL(row?.getAttribute("href") ?? "", "http://localhost");
    expect(url.pathname).toBe("/activities");
    expect(url.searchParams.get("activity")).toBe("buy-1");
    expect(url.searchParams.get("healthContext")).toBe("activity");
  });

  it("renders transfer date diagnostics as date-filtered transfer rows", () => {
    renderIssueSheet({
      ...baseIssue,
      severity: "ERROR",
      category: "DATA_CONSISTENCY",
      title: "2 transfer dates need review",
      message:
        "Some transfers are unclear: Wealthfolio cannot tell if money moved between your own accounts or entered/left your portfolio.",
      navigateAction: {
        route: "/activities",
        label: "Review Transactions",
        query: { types: "TRANSFER_IN,TRANSFER_OUT", healthContext: "activity" },
      },
      diagnostics: [
        {
          ...diagnosticMeta,
          fingerprint: "transfer-rrsp-2026-06-01",
          domain: "ledger",
          code: "TRANSFER_DATE_NEEDS_REVIEW",
          title: "Transfer needs review",
          explanation:
            "Review the transfers on this date. Match the two transactions if money moved between your accounts, or mark it external if money entered or left your portfolio.",
          evidence: [
            {
              label: "Transfer",
              value: "RRSP",
              route:
                "/activities?account=acc-rrsp&from=2026-06-01&to=2026-06-01&types=TRANSFER_IN%2CTRANSFER_OUT&healthContext=activity",
            },
            { label: "Date", value: "2026-06-01" },
          ],
          actions: [
            {
              primary: true,
              kind: "navigate",
              route: "/activities",
              query: {
                account: "acc-rrsp",
                from: "2026-06-01",
                to: "2026-06-01",
                types: "TRANSFER_IN,TRANSFER_OUT",
                healthContext: "activity",
              },
              label: "Review Transactions",
            },
          ],
        },
        {
          ...diagnosticMeta,
          fingerprint: "transfer-tfsa-2026-06-02",
          domain: "ledger",
          code: "TRANSFER_DATE_NEEDS_REVIEW",
          title: "Transfer needs review",
          explanation:
            "Review the transfers on this date. Match the two transactions if money moved between your accounts, or mark it external if money entered or left your portfolio.",
          evidence: [
            {
              label: "Transfer",
              value: "TFSA",
              route:
                "/activities?account=acc-tfsa&from=2026-06-02&to=2026-06-02&types=TRANSFER_IN%2CTRANSFER_OUT&healthContext=activity",
            },
            { label: "Date", value: "2026-06-02" },
          ],
          actions: [
            {
              primary: true,
              kind: "navigate",
              route: "/activities",
              query: {
                account: "acc-tfsa",
                from: "2026-06-02",
                to: "2026-06-02",
                types: "TRANSFER_IN,TRANSFER_OUT",
                healthContext: "activity",
              },
              label: "Review Transactions",
            },
          ],
        },
      ],
    });

    expect(screen.getByText("Transfer needs review")).toBeInTheDocument();
    expect(screen.queryByText("Item")).not.toBeInTheDocument();
    expect(screen.getAllByText("Transfer")).toHaveLength(2);
    expect(screen.getByText("2026-06-01")).toBeInTheDocument();
    expect(screen.getByText("2026-06-02")).toBeInTheDocument();

    const rrspUrl = new URL(
      screen.getByText("RRSP").closest("a")?.getAttribute("href") ?? "",
      "http://localhost",
    );
    expect(rrspUrl.pathname).toBe("/activities");
    expect(rrspUrl.searchParams.get("account")).toBe("acc-rrsp");
    expect(rrspUrl.searchParams.get("from")).toBe("2026-06-01");
    expect(rrspUrl.searchParams.get("to")).toBe("2026-06-01");
    expect(rrspUrl.searchParams.get("types")).toBe("TRANSFER_IN,TRANSFER_OUT");
    expect(rrspUrl.searchParams.get("healthContext")).toBe("activity");
  });

  it("keeps a one-section issue's action in the footer, below a long list", () => {
    const legs = Array.from({ length: 41 }, (_, index) => ({
      label: "Transaction",
      value: `Transfer In · ${index + 1} USD`,
      route: `/activities?id=leg-${index}`,
    }));
    renderIssueSheet({
      ...baseIssue,
      severity: "ERROR",
      category: "DATA_CONSISTENCY",
      title: "41 incomplete transfers detected",
      navigateAction: { route: "/activities/transfers", label: "Match transfers" },
      diagnostics: [
        {
          ...diagnosticMeta,
          domain: "ledger",
          code: "INVALID_TRANSFER_GROUP",
          title: "Transfer needs review",
          explanation: "This transfer is missing the other side of the move.",
          evidence: legs,
          actions: [
            {
              primary: true,
              kind: "navigate",
              route: "/activities/transfers",
              label: "Match transfers",
            },
          ],
        },
      ],
    });

    const links = screen.getAllByRole("link", { name: /Match transfers/i });
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute("href", "/activities/transfers");
    expect(screen.getByTestId("scroll-area")).not.toContainElement(links[0]);
  });

  it("opens a one-asset row whose provider is off at the asset, with settings first", () => {
    const assetRoute = "/holdings/119551?tab=quotes&healthContext=price";
    renderIssueSheet({
      ...baseIssue,
      severity: "ERROR",
      category: "PRICE_STALENESS",
      code: "quote_sync_provider_off",
      params: { count: 1, symbol: "119551", provider: "AMFI", providerId: "AMFI" },
      title: "AMFI is turned off for 119551",
      diagnostics: [
        {
          ...diagnosticMeta,
          domain: "marketData",
          code: "PREFERRED_PROVIDER_TURNED_OFF",
          title: "AMFI is turned off",
          explanation: "Price sync failed.",
          evidence: [{ label: "119551", value: "1 failure(s)", route: assetRoute }],
          actions: [
            {
              primary: true,
              kind: "navigate",
              route: "/settings/market-data",
              query: { healthContext: "marketData" },
              label: "Review Market Data",
            },
            {
              primary: false,
              kind: "fix",
              id: "retry_sync",
              label: "Retry Sync",
              payload: ["119551"],
            },
          ],
        },
      ],
    });

    expect(screen.getByRole("link", { name: /119551/ })).toHaveAttribute("href", assetRoute);
    const settings = screen.getByRole("link", { name: /View Market Data/i });
    expect(settings).toHaveAttribute("href", "/settings/market-data?healthContext=marketData");
    const retry = screen.getByRole("button", { name: /Retry Sync/i });
    expect(settings.compareDocumentPosition(retry) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("runs the primary fix action from the diagnostic action button", async () => {
    const user = userEvent.setup();
    const onRunFixAction = vi.fn();
    const fixIssue: HealthIssue = {
      ...diagnosticIssue,
      diagnostics: [
        {
          ...diagnosticMeta,
          fingerprint: "market-quote",
          domain: "marketData",
          code: "MISSING_MARKET_QUOTE",
          title: "No price found",
          explanation: "We couldn't find a price for this holding.",
          evidence: [{ label: "Asset", value: "XYZ — Example Corp" }],
          actions: [
            {
              primary: true,
              kind: "fix",
              id: "sync_prices",
              label: "Sync Prices",
              payload: ["asset_xyz"],
            },
          ],
        },
      ],
    };
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={fixIssue}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={onRunFixAction}
          isDismissed={false}
          onRestore={() => undefined}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Sync Prices/i }));

    expect(onRunFixAction).toHaveBeenCalledWith(
      expect.objectContaining({ id: "sync_prices", payload: ["asset_xyz"] }),
    );
  });

  it("runs a secondary fix action from the diagnostic action list", async () => {
    const user = userEvent.setup();
    const onRunFixAction = vi.fn();
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={diagnosticIssue}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={onRunFixAction}
          isDismissed={false}
          onRestore={() => undefined}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Rebuild History/i }));

    expect(onRunFixAction).toHaveBeenCalledWith(
      expect.objectContaining({ id: "rebuild_account_history", payload: ["acc-1"] }),
    );
  });

  it("groups missing price diagnostics by asset with missing-date summary", () => {
    renderIssueSheet({
      ...diagnosticIssue,
      title: "3 price dates need review",
      code: "data_incomplete_valuation_value",
      params: { count: 3 },
      diagnostics: [
        {
          ...diagnosticMeta,
          fingerprint: "aapl-2026-06-01",
          domain: "marketData",
          code: "MISSING_MARKET_QUOTE",
          messageKey: "valuation_missing_market_quote",
          title: "No price found",
          explanation:
            "Wealthfolio is missing the exact market price for this holding on the affected date.",
          date: "2026-06-01",
          evidence: [
            {
              label: "Asset",
              value: "AAPL — Apple Inc.",
              route: "/holdings/asset_aapl?tab=quotes&healthContext=price&date=2026-06-01",
            },
            { label: "Date", value: "2026-06-01" },
          ],
          entities: [{ kind: "asset", id: "asset_aapl", label: "AAPL — Apple Inc." }],
          actions: [
            {
              primary: true,
              kind: "fix",
              id: "sync_prices",
              label: "Sync Prices",
              payload: ["asset_aapl"],
            },
          ],
        },
        {
          ...diagnosticMeta,
          fingerprint: "aapl-2026-06-02",
          domain: "marketData",
          code: "MISSING_MARKET_QUOTE",
          messageKey: "valuation_missing_market_quote",
          title: "No price found",
          explanation:
            "Wealthfolio is missing the exact market price for this holding on the affected date.",
          date: "2026-06-02",
          evidence: [
            {
              label: "Asset",
              value: "AAPL — Apple Inc.",
              route: "/holdings/asset_aapl?tab=quotes&healthContext=price&date=2026-06-02",
            },
            { label: "Date", value: "2026-06-02" },
          ],
          entities: [{ kind: "asset", id: "asset_aapl", label: "AAPL — Apple Inc." }],
          actions: [
            {
              primary: true,
              kind: "fix",
              id: "sync_prices",
              label: "Sync Prices",
              payload: ["asset_aapl"],
            },
          ],
        },
        {
          ...diagnosticMeta,
          fingerprint: "msft-2026-06-02",
          domain: "marketData",
          code: "MISSING_MARKET_QUOTE",
          messageKey: "valuation_missing_market_quote",
          title: "No price found",
          explanation:
            "Wealthfolio is missing the exact market price for this holding on the affected date.",
          date: "2026-06-02",
          evidence: [
            {
              label: "Asset",
              value: "MSFT — Microsoft Corporation",
              route: "/holdings/asset_msft?tab=quotes&healthContext=price&date=2026-06-02",
            },
            { label: "Date", value: "2026-06-02" },
          ],
          entities: [{ kind: "asset", id: "asset_msft", label: "MSFT — Microsoft Corporation" }],
          actions: [
            {
              primary: true,
              kind: "fix",
              id: "sync_prices",
              label: "Sync Prices",
              payload: ["asset_msft"],
            },
          ],
        },
      ],
    });

    expect(screen.getAllByText("AAPL — Apple Inc.")).toHaveLength(1);
    expect(screen.getByText("MSFT — Microsoft Corporation")).toBeInTheDocument();
    expect(screen.getByText(/2 missing trading days/i)).toBeInTheDocument();
    expect(screen.getByText(/1 missing trading day/i)).toBeInTheDocument();
    expect(screen.getByText("Prices by investment")).toBeInTheDocument();
    expect(screen.getByText(/2 investments/i)).toBeInTheDocument();
    // Nothing was carried forward to these days: the issue's own explanation.
    expect(
      screen.getByText(
        /a 0 can mean the symbol is wrong or the price is too small for the provider to report/,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/carried-forward|holidays/i)).not.toBeInTheDocument();
    expect(screen.queryByText("About this issue")).not.toBeInTheDocument();
    expect(screen.queryByText("No price found")).not.toBeInTheDocument();

    const aaplUrl = new URL(
      screen.getByText("AAPL — Apple Inc.").closest("a")?.getAttribute("href") ?? "",
      "http://localhost",
    );
    expect(aaplUrl.pathname).toBe("/holdings/asset_aapl");
    expect(aaplUrl.searchParams.get("tab")).toBe("quotes");
    expect(aaplUrl.searchParams.get("healthContext")).toBe("price");
    expect(aaplUrl.searchParams.has("date")).toBe(false);
  });

  it("renders mixed diagnostic causes with their own copy", () => {
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={{
            ...diagnosticIssue,
            diagnostics: [
              {
                ...diagnosticMeta,
                fingerprint: "basis",
                code: "INCOMPLETE_BASIS_ACTIVITY",
                title: "Missing purchase price",
                explanation: "This buy has no price, so cost cannot be calculated.",
                evidence: [{ label: "Asset", value: "CGX — Cineplex Inc." }],
                actions: [
                  {
                    primary: true,
                    kind: "navigate",
                    route: "/activities",
                    query: { activity: "buy-1", healthContext: "activity" },
                    label: "Review Transaction",
                  },
                  {
                    primary: false,
                    kind: "fix",
                    id: "rebuild_account_history",
                    label: "Rebuild History",
                    payload: ["acc-1"],
                  },
                ],
              },
              {
                ...diagnosticMeta,
                fingerprint: "manual-value",
                domain: "marketData",
                code: "MISSING_MANUAL_VALUATION",
                title: "Missing manual valuation",
                explanation: "This manual holding needs a price before it can be valued.",
                evidence: [{ label: "Holding", value: "ALT — Private Fund" }],
                actions: [
                  {
                    primary: true,
                    kind: "navigate",
                    route: "/holdings/asset_alt",
                    query: { tab: "quotes" },
                    label: "Add Price",
                  },
                ],
              },
            ],
          }}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={noop}
          isDismissed={false}
          onRestore={() => undefined}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );

    expect(screen.getByText("Missing purchase price")).toBeInTheDocument();
    expect(
      screen.getByText("This buy has no price, so cost cannot be calculated."),
    ).toBeInTheDocument();
    expect(screen.getByText("Missing manual valuation")).toBeInTheDocument();
    expect(
      screen.getByText("This manual holding needs a price before it can be valued."),
    ).toBeInTheDocument();
    expect(screen.getByText("ALT — Private Fund")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Rebuild History/i })).toBeInTheDocument();
  });

  const mergeDiagnostic = (symbol: string) => ({
    ...diagnosticMeta,
    fingerprint: `split-${symbol}`,
    domain: "ledger" as const,
    code: "SPLIT_ASSET_IDENTITY",
    title: `${symbol} is recorded on both NEOE and XNEO`,
    explanation: "XNEO is the old code for NEOE.",
    evidence: [{ label: "Old record", value: `${symbol} on XNEO · 3 transactions` }],
    actions: [
      {
        primary: true,
        kind: "fix" as const,
        id: "merge_split_asset",
        label: `Merge ${symbol}`,
        payload: {
          pairs: [{ survivorAssetId: `${symbol}-neoe`, duplicateAssetId: `${symbol}-xneo` }],
        },
        confirm: "Price history: 12 overlapping days: 11 kept from NEOE, 1 kept from XNEO.",
      },
    ],
  });

  function renderWithFixHandler(issue: HealthIssue, onRunFixAction: (action: unknown) => void) {
    render(
      <MemoryRouter>
        <IssueDetailSheet
          issue={issue}
          open={true}
          onOpenChange={noop}
          onDismiss={noop}
          onFix={noop}
          onRunFixAction={onRunFixAction}
          isDismissed={false}
          onRestore={() => undefined}
          isRestoring={false}
          isDismissing={false}
          isFixing={false}
        />
      </MemoryRouter>,
    );
  }

  it("asks for confirmation before running a fix action that carries a confirm message", async () => {
    const user = userEvent.setup();
    const onRunFixAction = vi.fn();
    renderWithFixHandler(
      {
        ...diagnosticIssue,
        id: "split_asset_identity:abc",
        category: "DATA_CONSISTENCY",
        diagnostics: [mergeDiagnostic("VBG")],
      },
      onRunFixAction,
    );

    await user.click(screen.getByRole("button", { name: /Merge VBG/i }));
    expect(onRunFixAction).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Merge VBG" });
    expect(dialog).toHaveTextContent("11 kept from NEOE, 1 kept from XNEO");

    await user.click(screen.getByRole("button", { name: /^Confirm$/i }));
    expect(onRunFixAction).toHaveBeenCalledWith(
      expect.objectContaining({
        id: "merge_split_asset",
        payload: { pairs: [{ survivorAssetId: "VBG-neoe", duplicateAssetId: "VBG-xneo" }] },
      }),
    );
  });

  it("runs a fix action without a confirm message immediately", async () => {
    const user = userEvent.setup();
    const onRunFixAction = vi.fn();
    renderWithFixHandler(diagnosticIssue, onRunFixAction);

    await user.click(screen.getByRole("button", { name: /Rebuild History/i }));
    expect(onRunFixAction).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: /Rebuild History/i })).not.toBeInTheDocument();
  });

  it("renders a merge button for each split asset pair", () => {
    renderWithFixHandler(
      {
        ...diagnosticIssue,
        id: "split_asset_identity:abc",
        category: "DATA_CONSISTENCY",
        diagnostics: [mergeDiagnostic("EACC"), mergeDiagnostic("VBG")],
      },
      vi.fn(),
    );

    expect(screen.getByRole("button", { name: /Merge EACC/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Merge VBG/i })).toBeInTheDocument();
  });

  it("keeps an asset whose name contains 'date' as its own row", () => {
    renderIssueSheet({
      ...baseIssue,
      id: "manual_valuation:stale:hash",
      category: "PRICE_STALENESS",
      code: "price_manual_valuation_stale",
      params: { count: 2, name: "Updated home", days: 90 },
      title: "Valuations not updated for 2 assets",
      message: "Some manually valued assets haven't been updated in over 90 days.",
      affectedCount: 2,
      navigateAction: undefined,
      diagnostics: [
        {
          ...diagnosticMeta,
          domain: "marketData",
          code: "STALE_MANUAL_VALUATION",
          title: "Valuation not updated",
          explanation: "These values were entered by hand.",
          evidence: [
            {
              label: "Updated home",
              value: "last valued 2026-06-01 · 157 days ago",
              route: "/holdings/home?tab=history",
            },
            {
              label: "Car",
              value: "last valued 2026-03-01 · 249 days ago",
              route: "/holdings/car?tab=history",
            },
          ],
          actions: [],
        },
      ],
    });

    expect(screen.getByText("Updated home")).toBeInTheDocument();
    expect(screen.getByText("last valued 2026-06-01 · 157 days ago")).toBeInTheDocument();
    expect(screen.getByText("Car")).toBeInTheDocument();
  });
});

// Exercise the same evidence path the health service supplies, in both directions.
describe("localized engine activity evidence", () => {
  it.each([
    ["fr", frHealth, "ltr"],
    ["ar", arHealth, "rtl"],
  ] as const)("shows the reason and activity ID in %s", async (language, catalog, direction) => {
    i18n.addResourceBundle(language, "health", catalog);
    const previousLanguage = i18n.language;
    const previousDirection = document.documentElement.dir;
    document.documentElement.dir = direction;
    await i18n.changeLanguage(language);
    try {
      renderIssueSheet({
        ...baseIssue,
        id: "missing_activity_amount:hash",
        code: "data_missing_activity_amount",
        params: { count: 1 },
        title: "Transaction has no amount",
        message: "Review these transactions",
        details: "raw English details",
        diagnostics: [
          {
            ...diagnosticMeta,
            code: "MISSING_ACTIVITY_AMOUNT",
            messageKey: "issue:data_missing_activity_amount",
            title: "Transaction has no amount",
            explanation: "Review these transactions",
            actions: [],
            evidence: [
              {
                label: "Item",
                value: "Brokerage — 2025-01-06",
                route: "/activities?activity=fee-1&healthContext=activity",
                activityIssue: {
                  activityId: "fee-1",
                  kind: "MISSING_AMOUNT",
                  message: "raw English message",
                  reason: { code: "MISSING_FINAL_CASH" },
                },
              },
            ],
          },
        ],
      });
      expect(screen.getByText(catalog.activityReasons.missing_final_cash)).toBeInTheDocument();
      expect(
        screen.getByText(
          (text) =>
            text.replace(/\p{Bidi_Control}/gu, "") ===
            catalog.activityReasons.activity_id.replace("{{id}}", "fee-1"),
        ),
      ).toBeInTheDocument();
      expect(screen.queryByText("raw English message")).not.toBeInTheDocument();
      expect(screen.queryByText("raw English details")).not.toBeInTheDocument();
      expect(screen.queryByText("Transaction has no amount")).not.toBeInTheDocument();
      expect(screen.queryByText("Review these transactions")).not.toBeInTheDocument();
      expect(screen.getByRole("link", { name: /Brokerage/ })).toHaveAttribute(
        "href",
        "/activities?activity=fee-1&healthContext=activity",
      );
    } finally {
      document.documentElement.dir = previousDirection;
      await act(async () => i18n.changeLanguage(previousLanguage));
    }
  });
});

describe("localized ordinary diagnostic sections", () => {
  const quoteIssue = (messageKey: string, title: string, explanation: string): HealthIssue => ({
    ...baseIssue,
    id: "quote_sync:warning:hash",
    category: "PRICE_STALENESS",
    code: "quote_sync_warning",
    params: { count: 1, symbol: "AAPL" },
    title: "Sync issues for AAPL",
    message: "Some assets are having trouble syncing prices.",
    navigateAction: undefined,
    diagnostics: [
      {
        ...diagnosticMeta,
        code: "QUOTE_SYNC_FAILED",
        messageKey,
        title,
        explanation,
        evidence: [{ label: "AAPL", value: "2 failures" }],
        actions: [],
      },
    ],
  });

  it.each([
    [
      "invalid_symbol_or_provider",
      "Problème de symbole ou de fournisseur",
      frHealth.diagnostics.invalid_symbol_or_provider.explanation,
    ],
    [
      "quote_sync_failed",
      "Échec de la synchronisation des cours",
      frHealth.diagnostics.quote_sync_failed.explanation,
    ],
  ])("renders French headings and explanations for %s", async (key, title, explanation) => {
    i18n.addResourceBundle("fr", "health", frHealth);
    const previous = i18n.language;
    await i18n.changeLanguage("fr");
    try {
      renderIssueSheet(
        quoteIssue(key, "English diagnostic heading", "English diagnostic explanation"),
      );
      expect(screen.getByText(title)).toBeInTheDocument();
      expect(screen.getByText(explanation)).toBeInTheDocument();
      expect(screen.queryByText("English diagnostic heading")).not.toBeInTheDocument();
      expect(screen.queryByText("English diagnostic explanation")).not.toBeInTheDocument();
    } finally {
      await act(async () => i18n.changeLanguage(previous));
    }
  });

  it("renders backend copy for an unknown key, even when the diagnostic code is known", async () => {
    i18n.addResourceBundle("fr", "health", frHealth);
    const previous = i18n.language;
    await i18n.changeLanguage("fr");
    try {
      renderIssueSheet(quoteIssue("future_diagnostic", "Backend heading", "Backend explanation"));
      expect(screen.getByText("Backend heading")).toBeInTheDocument();
      expect(screen.getByText("Backend explanation")).toBeInTheDocument();
    } finally {
      await act(async () => i18n.changeLanguage(previous));
    }
  });

  it("keeps different message keys separate and translates empty evidence rows", async () => {
    i18n.addResourceBundle("fr", "health", frHealth);
    const previous = i18n.language;
    await i18n.changeLanguage("fr");
    try {
      const issue = quoteIssue("invalid_symbol_or_provider", "Raw heading", "Raw explanation");
      const [first] = issue.diagnostics ?? [];
      renderIssueSheet({
        ...issue,
        diagnostics: [
          { ...first, evidence: [] },
          { ...first, fingerprint: "second", messageKey: "quote_sync_failed", evidence: [] },
        ],
      });
      expect(screen.getAllByText("Problème de symbole ou de fournisseur")).toHaveLength(2);
      expect(screen.getAllByText("Échec de la synchronisation des cours")).toHaveLength(2);
      expect(screen.queryByText("Raw heading")).not.toBeInTheDocument();
    } finally {
      await act(async () => i18n.changeLanguage(previous));
    }
  });
});
