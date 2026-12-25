import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import { Dialog, DialogContent } from "@wealthfolio/ui/components/ui/dialog";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AccountForm } from "./account-form";
import enCommon from "@/i18n/locales/en/common.json";

const openUrl = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
const platformAdapters = vi.hoisted(() => ({
  getInstitutions: vi.fn(),
  createInstitution: vi.fn(),
}));
vi.mock("@/adapters", () => ({
  openUrlInBrowser: openUrl,
  getEntityImage: vi.fn().mockResolvedValue(null),
  ...platformAdapters,
}));

const BANK = { id: "bank-1", name: "Credit Union", url: "", kind: "INSTITUTION" };
const BROKER = { id: "QUESTRADE", name: "Questrade", url: "", kind: "BROKERAGE" };

const mutations = vi.hoisted(() => ({
  create: vi.fn(),
  update: vi.fn(),
}));
vi.mock("./use-account-mutations", () => ({
  useAccountMutations: () => ({
    createAccountMutation: { mutate: mutations.create },
    updateAccountMutation: { mutate: mutations.update, mutateAsync: mutations.update },
  }),
}));
const spending = vi.hoisted(() => ({ isEnabled: true }));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => spending,
}));
vi.mock("@/hooks/use-taxonomies", () => ({ useTaxonomy: () => ({ data: undefined }) }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) =>
      key === "common:validation.accountNumberMax" ? enCommon.validation.accountNumberMax : key,
    i18n: { resolvedLanguage: "en", language: "en" },
  }),
}));
vi.mock("@wealthfolio/ui", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@wealthfolio/ui")>()),
  ResponsiveSelect: ({
    value,
    onValueChange,
    options,
    disabled,
    "aria-label": label,
  }: {
    value: string;
    onValueChange: (value: string) => void;
    options: { value: string; label: string }[];
    disabled?: boolean;
    "aria-label"?: string;
  }) => (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(event) => onValueChange(event.target.value)}
    >
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  ),
}));

if (typeof ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe = vi.fn();
    unobserve = vi.fn();
    disconnect = vi.fn();
  } as unknown as typeof ResizeObserver;
}

const METHOD_LABEL = "settings:accounts.form_cost_basis_method_label";

function renderForm(
  overrides: Partial<Parameters<typeof AccountForm>[0]["defaultValues"]> = {},
  {
    isSynced = false,
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } }),
    onSuccess,
  }: { isSynced?: boolean; client?: QueryClient; onSuccess?: () => void } = {},
) {
  const defaultValues = {
    id: "8f14e45f-ceea-4e7a-9b5e-3c1d2a6b7f90",
    name: "Brokerage",
    accountType: "SECURITIES" as const,
    currency: "USD",
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS" as const,
    ...overrides,
  };
  return render(
    <MemoryRouter>
      <QueryClientProvider client={client}>
        <Dialog open>
          <DialogContent>
            <AccountForm defaultValues={defaultValues} isSynced={isSynced} onSuccess={onSuccess} />
          </DialogContent>
        </Dialog>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

function openTracking() {
  fireEvent.click(screen.getByRole("tab", { name: "settings:accounts.form_tab_tracking" }));
}

// The cost basis section's toggle: its label, and its value while collapsed.
const toggle = () => screen.getByRole("button", { name: new RegExp(METHOD_LABEL) });

function expand() {
  openTracking();
  fireEvent.click(toggle());
}

describe("AccountForm cost basis method", () => {
  beforeEach(() => mutations.update.mockClear());

  it("stores the chosen method and keeps the rest of the account's meta", async () => {
    renderForm({
      meta: JSON.stringify({
        accounting: { cost_basis_method: "FIFO", costBasisProfile: "GENERIC" },
        broker: { note: "kept" },
      }),
    });
    expand();
    const select = screen.getByLabelText(METHOD_LABEL);
    expect(select).toHaveValue("FIFO");

    fireEvent.change(select, { target: { value: "WAC" } });
    fireEvent.click(screen.getByTestId("account-submit-button"));

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    const submitted = mutations.update.mock.calls[0][0] as { meta: string };
    expect(JSON.parse(submitted.meta)).toEqual({
      accounting: { costBasisProfile: "GENERIC", costBasisMethod: "WAC" },
      broker: { note: "kept" },
    });
  });

  it("offers every method the engine computes, FIFO first", () => {
    renderForm({ meta: undefined });
    expand();
    const options = within(screen.getByLabelText(METHOD_LABEL))
      .getAllByRole("option")
      .map((option) => (option as HTMLOptionElement).value);
    expect(options).toEqual(["FIFO", "LIFO", "HIFO", "WAC"]);
  });

  it.each([["LIFO"], ["HIFO"]])("stores %s", async (method) => {
    renderForm({ meta: undefined });
    expand();
    fireEvent.change(screen.getByLabelText(METHOD_LABEL), { target: { value: method } });
    fireEvent.click(screen.getByTestId("account-submit-button"));

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    const submitted = mutations.update.mock.calls[0][0] as { meta: string };
    expect(JSON.parse(submitted.meta)).toEqual({ accounting: { costBasisMethod: method } });
  });

  it("stays collapsed on FIFO, the default, showing the method", () => {
    renderForm({ meta: undefined });
    openTracking();
    expect(toggle()).toHaveAttribute("aria-expanded", "false");
    expect(toggle()).toHaveTextContent("FIFO");
    expect(screen.queryByLabelText(METHOD_LABEL)).not.toBeInTheDocument();

    expand();
    expect(screen.getByLabelText(METHOD_LABEL)).toHaveValue("FIFO");
  });

  it("opens on its own for an account on another method", () => {
    renderForm({ meta: JSON.stringify({ accounting: { costBasisMethod: "WAC" } }) });
    openTracking();
    expect(toggle()).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByLabelText(METHOD_LABEL)).toHaveValue("WAC");
  });

  it("says saving recalculates history only once the method changes", () => {
    renderForm({ meta: undefined });
    expand();
    const note = "settings:accounts.form_cost_basis_method_changed";
    expect(screen.queryByText(note)).not.toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(METHOD_LABEL), { target: { value: "WAC" } });
    expect(screen.getByText(note)).toBeInTheDocument();
  });

  it("shows a stored method the engine does not compute as unsupported", () => {
    // Core reads codes exactly: "wac" is not WAC, and the account is refused.
    renderForm({ meta: JSON.stringify({ accounting: { costBasisMethod: "wac" } }) });
    openTracking();
    const select = screen.getByLabelText(METHOD_LABEL);
    expect(select).toHaveValue("wac");
    expect(
      screen.getByRole("option", { name: "settings:accounts.form_cost_basis_method_unsupported" }),
    ).toBeInTheDocument();
  });

  it.each([["null"], ["[1]"], ["7"], ["not json"]])(
    "stores the method when the meta is %s",
    async (meta) => {
      renderForm({ meta });
      expand();
      fireEvent.change(screen.getByLabelText(METHOD_LABEL), { target: { value: "WAC" } });
      fireEvent.click(screen.getByTestId("account-submit-button"));

      await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
      const submitted = mutations.update.mock.calls[0][0] as { meta: string };
      expect(JSON.parse(submitted.meta)).toEqual({ accounting: { costBasisMethod: "WAC" } });
    },
  );

  it("offers no method where the account keeps no lots", () => {
    renderForm({ trackingMode: "HOLDINGS" });
    expect(
      screen.queryByRole("button", { name: new RegExp(METHOD_LABEL) }),
    ).not.toBeInTheDocument();
  });
});

describe("AccountForm include in", () => {
  beforeEach(() => {
    spending.isEnabled = true;
    mutations.update.mockClear();
    mutations.create.mockClear();
  });

  const shown = () =>
    ["investments", "netWorth", "spending"].filter((tab) =>
      screen.queryByTestId(`include-in-${tab}`),
    );

  it.each([
    ["CASH", ["investments", "netWorth", "spending"]],
    ["SECURITIES", ["investments", "netWorth"]],
    ["CRYPTOCURRENCY", ["investments", "netWorth"]],
    ["CREDIT_CARD", ["netWorth", "spending"]],
  ] as const)("offers %s the tabs that can count it", (accountType, tabs) => {
    renderForm({ accountType });
    expect(shown()).toEqual(tabs);
  });

  it("offers no Spending switch while Spending is off", () => {
    spending.isEnabled = false;
    renderForm({ accountType: "CASH" });
    expect(shown()).toEqual(["investments", "netWorth"]);
  });

  it("saves the one that changed and keeps the other settings", async () => {
    renderForm({
      accountType: "CASH",
      meta: '{"allocation":{"cashCategoryId":"FIXED_INCOME"},"includeIn":{"spending":false}}',
    });
    openTracking();
    expect(screen.getByTestId("include-in-spending")).not.toBeChecked();
    fireEvent.click(screen.getByTestId("include-in-investments"));
    fireEvent.click(screen.getByTestId("account-submit-button"));

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    const { meta } = mutations.update.mock.calls[0][0] as { meta: string };
    expect(JSON.parse(meta)).toEqual({
      allocation: { cashCategoryId: "FIXED_INCOME" },
      includeIn: { spending: false, investments: false },
    });
  });

  it("saves the choice with a new account", async () => {
    renderForm({ id: undefined, accountType: "CASH" });
    fireEvent.click(screen.getByTestId("include-in-netWorth"));
    fireEvent.click(screen.getByTestId("account-submit-button"));

    await waitFor(() => expect(mutations.create).toHaveBeenCalledTimes(1));
    const { meta } = mutations.create.mock.calls[0][0] as { meta: string };
    expect(JSON.parse(meta)).toEqual({ includeIn: { netWorth: false } });
  });
});

describe("AccountForm group", () => {
  beforeEach(() => mutations.update.mockClear());

  it("sends null when the group is cleared", async () => {
    renderForm({ group: "Retirement" });
    fireEvent.change(screen.getByLabelText(/settings:accounts_form_group_label/), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByTestId("account-submit-button"));

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ group: null });
  });
});

describe("AccountForm institution", () => {
  const INSTITUTION = /^account:institution/;
  const institutionSelect = () => screen.getByLabelText(INSTITUTION, { selector: "select" });
  const submit = () => fireEvent.click(screen.getByTestId("account-submit-button"));

  beforeEach(() => {
    mutations.create.mockClear();
    mutations.update.mockClear();
    platformAdapters.getInstitutions.mockReset().mockResolvedValue([BANK, BROKER]);
    platformAdapters.createInstitution.mockReset();
  });

  it("links a manual account to a chosen institution, Connect ones included", async () => {
    renderForm();
    await waitFor(() =>
      expect(within(institutionSelect()).getByRole("option", { name: "Questrade" })).toBeTruthy(),
    );
    fireEvent.change(institutionSelect(), { target: { value: "QUESTRADE" } });
    submit();

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ platformId: "QUESTRADE" });
  });

  it("sends null when the institution is removed", async () => {
    renderForm({ platformId: "bank-1" });
    await waitFor(() => expect(institutionSelect()).toHaveValue("bank-1"));
    fireEvent.change(institutionSelect(), { target: { value: "__none__" } });
    submit();

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ platformId: null });
  });

  it("creates a new institution inline and links it", async () => {
    const created = { id: "bank-new", name: "My Bank", url: "", kind: "INSTITUTION" };
    platformAdapters.createInstitution.mockResolvedValue(created);
    renderForm();
    await waitFor(() => expect(platformAdapters.getInstitutions).toHaveBeenCalled());

    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    fireEvent.change(screen.getByTestId("institution-new-name"), {
      target: { value: "My Bank" },
    });
    // The refetch after creating lists the new institution.
    platformAdapters.getInstitutions.mockResolvedValue([BANK, BROKER, created]);
    fireEvent.click(screen.getByTestId("institution-new-add"));
    await waitFor(() => expect(platformAdapters.createInstitution).toHaveBeenCalledWith("My Bank"));
    await waitFor(() => expect(institutionSelect()).toHaveValue("bank-new"));

    submit();
    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ platformId: "bank-new" });
  });

  it("locks the picker, and adds once, while a new institution is being created", async () => {
    const created = { id: "bank-new", name: "My Bank", url: "", kind: "INSTITUTION" };
    let finish: (platform: typeof created) => void = () => undefined;
    platformAdapters.createInstitution.mockReturnValue(
      new Promise<typeof created>((resolve) => {
        finish = resolve;
      }),
    );
    renderForm({ platformId: "bank-1" });
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    const name = screen.getByTestId("institution-new-name");
    fireEvent.change(name, { target: { value: "My Bank" } });
    fireEvent.keyDown(name, { key: "Enter" });
    await waitFor(() => expect(institutionSelect()).toBeDisabled());
    // A name edited now would be lost when the request finishes.
    expect(name).toHaveAttribute("readonly");
    fireEvent.keyDown(name, { key: "Enter" });

    platformAdapters.getInstitutions.mockResolvedValue([BANK, BROKER, created]);
    finish(created);
    await waitFor(() => expect(institutionSelect()).toBeEnabled());
    expect(platformAdapters.createInstitution).toHaveBeenCalledTimes(1);
    expect(institutionSelect()).toHaveValue("bank-new");
  });

  it("can't be saved until the new institution is added, then saves with it", async () => {
    const created = { id: "bank-new", name: "My Bank", url: "", kind: "INSTITUTION" };
    let finish: (platform: typeof created) => void = () => undefined;
    platformAdapters.createInstitution.mockReturnValue(
      new Promise<typeof created>((resolve) => {
        finish = resolve;
      }),
    );
    renderForm({ platformId: "bank-1" });
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    fireEvent.change(screen.getByTestId("institution-new-name"), { target: { value: "My Bank" } });
    expect(screen.getByTestId("account-submit-button")).toBeEnabled();
    fireEvent.click(screen.getByTestId("institution-new-add"));
    await waitFor(() => expect(screen.getByTestId("account-submit-button")).toBeDisabled());
    submit();

    platformAdapters.getInstitutions.mockResolvedValue([BANK, BROKER, created]);
    finish(created);
    await waitFor(() => expect(screen.getByTestId("account-submit-button")).toBeEnabled());
    expect(mutations.update).not.toHaveBeenCalled();

    submit();
    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ platformId: "bank-new" });
  });

  it("can be saved while another form's new institution is still being added", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    platformAdapters.createInstitution.mockReturnValue(new Promise(() => undefined));
    const first = renderForm({ platformId: "bank-1" }, { client });
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    fireEvent.change(screen.getByTestId("institution-new-name"), { target: { value: "My Bank" } });
    fireEvent.click(screen.getByTestId("institution-new-add"));
    await waitFor(() => expect(screen.getByTestId("account-submit-button")).toBeDisabled());
    first.unmount();

    renderForm({ id: "another-account" }, { client });
    expect(client.isMutating()).toBe(1);
    expect(screen.getByTestId("account-submit-button")).toBeEnabled();
  });

  it("can be saved again if adding the institution fails", async () => {
    let fail: (error: Error) => void = () => undefined;
    platformAdapters.createInstitution.mockReturnValue(
      new Promise((_, reject) => {
        fail = reject;
      }),
    );
    renderForm({ platformId: "bank-1" });
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    fireEvent.change(screen.getByTestId("institution-new-name"), { target: { value: "My Bank" } });
    fireEvent.click(screen.getByTestId("institution-new-add"));
    await waitFor(() => expect(screen.getByTestId("account-submit-button")).toBeDisabled());

    fail(new Error("failed"));
    await waitFor(() => expect(screen.getByTestId("account-submit-button")).toBeEnabled());
  });

  it.each([
    ["composing", { isComposing: true }],
    ["WebKit key code 229", { keyCode: 229 }],
  ])("does not add an institution while its name is being composed (%s)", async (_, composing) => {
    platformAdapters.createInstitution.mockResolvedValue({ id: "new", name: "日本", url: "" });
    renderForm();
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    const name = screen.getByTestId("institution-new-name");
    fireEvent.change(name, { target: { value: "日本" } });

    fireEvent.keyDown(name, { key: "Enter", ...composing });
    // The mutation would start after this tick.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(platformAdapters.createInstitution).not.toHaveBeenCalled();

    fireEvent.keyDown(name, { key: "Enter" });
    await waitFor(() => expect(platformAdapters.createInstitution).toHaveBeenCalledWith("日本"));
  });

  it("shows a synced account's institution read-only and never sends it", async () => {
    renderForm({ platformId: "QUESTRADE" }, { isSynced: true });
    await waitFor(() => expect(screen.getByDisplayValue("Questrade")).toHaveAttribute("readonly"));
    expect(screen.queryByLabelText(INSTITUTION, { selector: "select" })).toBeNull();
    submit();

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    // Undefined is left out of the request, so the backend keeps the broker's.
    expect(mutations.update.mock.calls[0][0].platformId).toBeUndefined();
  });

  it("is optional, and leads to the Institutions page, closing the form", () => {
    const close = vi.fn();
    renderForm({}, { onSuccess: close });
    const field = within(screen.getByTestId("institution-field"));
    expect(field.getByText("settings:accounts.form_optional")).toBeTruthy();
    const link = field.getByRole("link", { name: "settings:institutions.manage" });
    expect(link).toHaveAttribute("href", "/settings/accounts/institutions");
    fireEvent.click(link);
    expect(close).toHaveBeenCalledOnce();
  });

  it("asks before leaving for the Institutions page with unsaved changes", async () => {
    const close = vi.fn();
    renderForm({}, { onSuccess: close });
    fireEvent.change(screen.getByDisplayValue("Brokerage"), { target: { value: "Edited" } });
    const link = screen.getByRole("link", { name: "settings:institutions.manage" });
    fireEvent.click(link);
    fireEvent.click(await screen.findByRole("button", { name: "holdings:keep_editing" }));
    expect(close).not.toHaveBeenCalled();
    expect(screen.getByDisplayValue("Edited")).toBeTruthy();

    fireEvent.click(link);
    fireEvent.click(await screen.findByRole("button", { name: "holdings:discard" }));
    expect(close).toHaveBeenCalledOnce();
  });

  it("also asks before leaving with a new institution's name typed but not added", () => {
    const close = vi.fn();
    renderForm({}, { onSuccess: close });
    fireEvent.change(institutionSelect(), { target: { value: "__new__" } });
    fireEvent.change(screen.getByTestId("institution-new-name"), { target: { value: "My Bank" } });
    fireEvent.click(screen.getByRole("link", { name: "settings:institutions.manage" }));
    expect(close).not.toHaveBeenCalled();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
  });

  it("offers the account logo upload for a saved account only", () => {
    renderForm();
    expect(screen.getByTestId("account-logo-button")).toBeTruthy();
  });
});

describe("AccountForm account number", () => {
  beforeEach(() => {
    mutations.create.mockClear();
    mutations.update.mockClear();
  });

  const NUMBER_LABEL = "settings:accounts.form_account_number_label";
  const numberInput = () => screen.getByLabelText(new RegExp(NUMBER_LABEL));
  const OPTIONAL = "settings:accounts.form_optional";
  const submit = () => fireEvent.click(screen.getByTestId("account-submit-button"));

  it("sends the number typed for a manual account, trimmed", async () => {
    renderForm({ accountNumber: "NL91ABNA0417164300" });
    expect(numberInput()).toHaveValue("NL91ABNA0417164300");
    expect(numberInput()).toBeEnabled();
    expect(screen.getByText("settings:accounts.form_account_number_hint")).toBeInTheDocument();
    // Group and number are the identity fields an account can leave out.
    expect(numberInput()).toHaveAccessibleName(`${NUMBER_LABEL}${OPTIONAL}`);
    expect(screen.getByLabelText(/settings:accounts_form_group_label/)).toHaveAccessibleName(
      `settings:accounts_form_group_label${OPTIONAL}`,
    );

    fireEvent.change(numberInput(), { target: { value: "  DE89 3704 0044 0532 0130 00 " } });
    submit();

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({
      accountNumber: "DE89 3704 0044 0532 0130 00",
    });
  });

  it("sends an empty number when the field is cleared, so the stored one is removed", async () => {
    renderForm({ accountNumber: "4100" });
    fireEvent.change(numberInput(), { target: { value: "" } });
    submit();

    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    expect(mutations.update.mock.calls[0][0]).toMatchObject({ accountNumber: "" });
  });

  it("refuses a number longer than 64 characters", async () => {
    renderForm({ accountNumber: "" });
    fireEvent.change(numberInput(), { target: { value: "9".repeat(65) } });
    submit();

    expect(
      await screen.findByText("Account number must not be longer than 64 characters."),
    ).toBeInTheDocument();
    expect(mutations.update).not.toHaveBeenCalled();
  });

  it("shows a synced account's number read-only and never sends it", async () => {
    // Longer than a manual number may be: the broker's value must not block saving.
    const brokerNumber = `BRK-${"0".repeat(70)}`;
    renderForm({ accountNumber: brokerNumber }, { isSynced: true });
    expect(numberInput()).toHaveValue(brokerNumber);
    expect(numberInput()).toBeDisabled();
    expect(numberInput()).toHaveAccessibleName(NUMBER_LABEL);
    expect(screen.getByText("settings:accounts.form_account_number_synced")).toBeInTheDocument();

    submit();
    await waitFor(() => expect(mutations.update).toHaveBeenCalledTimes(1));
    // Both runtimes send JSON, which leaves an undefined number out.
    const submitted = mutations.update.mock.calls[0][0] as Record<string, unknown>;
    expect(JSON.parse(JSON.stringify(submitted))).not.toHaveProperty("accountNumber");
  });
});

describe("AccountForm tabs", () => {
  beforeEach(() => mutations.update.mockClear());

  const tab = (name: string) =>
    screen.getByRole("tab", { name: `settings:accounts.form_tab_${name}` });

  it("opens on General, and on Tracking for an account that needs a mode", () => {
    const { unmount } = renderForm();
    expect(tab("general")).toHaveAttribute("aria-selected", "true");
    unmount();
    renderForm({ trackingMode: "NOT_SET" });
    expect(tab("tracking")).toHaveAttribute("aria-selected", "true");
  });

  it("shows the tab with the error when saving", async () => {
    renderForm({ name: "A" });
    openTracking();
    fireEvent.click(screen.getByTestId("account-submit-button"));
    await waitFor(() => expect(tab("general")).toHaveAttribute("aria-selected", "true"));
    expect(mutations.update).not.toHaveBeenCalled();
  });

  it("has no tabs for a new account", () => {
    renderForm({ id: undefined });
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
  });
});

describe("AccountForm documentation links", () => {
  beforeEach(() => openUrl.mockClear());

  it.each(["NOT_SET", "HOLDINGS"] as const)(
    "opens tracking-mode help through the platform adapter for %s",
    (trackingMode) => {
      renderForm({ trackingMode });
      if (trackingMode === "HOLDINGS") openTracking();
      const link = screen.getByRole("link", { name: "settings:accounts.form_learn_more" });
      expect(link).toHaveAttribute("href", "https://wealthfolio.app/docs/concepts/tracking-modes/");
      expect(fireEvent.click(link)).toBe(false);
      expect(openUrl).toHaveBeenCalledExactlyOnceWith(
        "https://wealthfolio.app/docs/concepts/tracking-modes/",
      );
      expect(mutations.create).not.toHaveBeenCalled();
    },
  );
});
