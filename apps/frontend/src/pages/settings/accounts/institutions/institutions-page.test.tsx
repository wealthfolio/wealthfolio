import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { QueryKeys } from "@/lib/query-keys";
import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import SettingsInstitutionsPage from "./institutions-page";

const adapters = vi.hoisted(() => ({
  getInstitutions: vi.fn(),
  createInstitution: vi.fn(),
  renameInstitution: vi.fn(),
  deleteInstitution: vi.fn(),
  getEntityImage: vi.fn().mockResolvedValue(null),
}));
vi.mock("@/adapters", () => adapters);
const ACCOUNTS = [
  { id: "a", platformId: "bank-1" },
  { id: "b", platformId: "bank-1" },
  { id: "c", platformId: null },
];
const useAccounts = vi.hoisted(() => vi.fn());
vi.mock("@/hooks/use-accounts", () => ({ useAccounts }));
vi.mock("@/components/institution-logo", () => ({
  InstitutionLogo: () => null,
  InstitutionLogoDialog: ({ institution }: { institution: { id: string } }) => (
    <div>{`logo-dialog:${institution.id}`}</div>
  ),
}));
vi.mock("react-i18next", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-i18next")>()),
  useTranslation: () => ({
    t: (key: string, values?: Record<string, unknown>) =>
      values ? `${key} ${Object.values(values).join(" ")}` : key,
  }),
}));

const BANK = { id: "bank-1", name: "Credit Union", url: "", externalId: null, kind: "INSTITUTION" };
const OTHER = { id: "bank-2", name: "Other Bank", url: "", externalId: null, kind: "INSTITUTION" };
const BROKER = { id: "QUESTRADE", name: "Questrade", url: "", externalId: "x", kind: "BROKERAGE" };

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const invalidate = vi.spyOn(client, "invalidateQueries");
  render(
    <MemoryRouter>
      <QueryClientProvider client={client}>
        <SettingsInstitutionsPage />
      </QueryClientProvider>
    </MemoryRouter>,
  );
  return { invalidated: () => invalidate.mock.calls.map(([filters]) => filters?.queryKey?.[0]) };
}

async function openActions(name: string) {
  const trigger = await screen.findByRole("button", {
    name: `settings:institutions.actions ${name}`,
  });
  fireEvent.click(trigger);
  return within(await screen.findByRole("menu"));
}

describe("SettingsInstitutionsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapters.getInstitutions.mockResolvedValue([OTHER, BROKER, BANK]);
    useAccounts.mockReturnValue({ accounts: ACCOUNTS });
  });

  it("lists institutions by name with how many accounts each has", async () => {
    renderPage();
    const rows = (await screen.findAllByRole("listitem")).map((row) => row.textContent);
    expect(rows).toEqual([
      "Credit Uniondashboard:accounts_count 2",
      "Other Bankdashboard:accounts_count 0",
      "Questradesettings:institutions.connecteddashboard:accounts_count 0",
    ]);
  });

  it.each([{ isLoading: true }, { isError: true }])(
    "shows no account count while the accounts are unknown (%o)",
    async (state) => {
      useAccounts.mockReturnValue({ accounts: [], ...state });
      renderPage();
      const rows = (await screen.findAllByRole("listitem")).map((row) => row.textContent);
      expect(rows[0]).toBe("Credit Union");
    },
  );

  it("lets only the logo of a connected broker's institution change", async () => {
    renderPage();
    const menu = await openActions("Questrade");
    expect(menu.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "common:image.change_logo",
    ]);
    fireEvent.click(menu.getByRole("menuitem"));
    expect(await screen.findByText("logo-dialog:QUESTRADE")).toBeInTheDocument();
  });

  it("edits an institution's name and logo, unless another one has the name", async () => {
    adapters.renameInstitution.mockResolvedValue({ ...BANK, name: "My Bank" });
    renderPage();
    const menu = await openActions("Credit Union");
    expect(menu.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "common:edit",
      "common:delete",
    ]);
    fireEvent.click(menu.getByText("common:edit"));
    const name = await screen.findByLabelText("common:name");
    const save = screen.getByRole("button", { name: "common:save" });

    fireEvent.click(screen.getByRole("button", { name: "common:image.change_logo" }));
    expect(screen.getByText("logo-dialog:bank-1")).toBeInTheDocument();

    fireEvent.change(name, { target: { value: "other bank" } });
    expect(screen.getByRole("alert")).toHaveTextContent("settings:institutions.name_taken");
    expect(save).toBeDisabled();

    fireEvent.change(name, { target: { value: " My Bank " } });
    fireEvent.click(save);
    await waitFor(() =>
      expect(adapters.renameInstitution).toHaveBeenCalledWith("bank-1", "My Bank"),
    );
    await waitFor(() => expect(screen.queryByLabelText("common:name")).toBeNull());
  });

  it("closes without renaming when only the logo changed", async () => {
    renderPage();
    const menu = await openActions("Credit Union");
    fireEvent.click(menu.getByText("common:edit"));
    fireEvent.click(await screen.findByRole("button", { name: "common:save" }));
    await waitFor(() => expect(screen.queryByLabelText("common:name")).toBeNull());
    expect(adapters.renameInstitution).not.toHaveBeenCalled();
  });

  it("deletes after confirming, and reads accounts and logos again", async () => {
    adapters.deleteInstitution.mockResolvedValue(undefined);
    const { invalidated } = renderPage();
    const menu = await openActions("Credit Union");
    fireEvent.click(menu.getByText("common:delete"));
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(adapters.deleteInstitution).not.toHaveBeenCalled();

    fireEvent.click(dialog.getByRole("button", { name: "common:delete" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(adapters.deleteInstitution.mock.calls[0][0]).toBe("bank-1");
    expect(invalidated()).toEqual([
      QueryKeys.PLATFORMS,
      QueryKeys.ACCOUNTS,
      QueryKeys.ENTITY_IMAGE_INDEX,
    ]);
  });

  it("adds an institution", async () => {
    adapters.createInstitution.mockResolvedValue({ ...BANK, id: "new", name: "New" });
    renderPage();
    // Phones get an icon button, wider screens one with its text.
    fireEvent.click(screen.getAllByRole("button", { name: "settings:institutions.add" })[0]);
    fireEvent.change(await screen.findByLabelText("common:name"), { target: { value: "New" } });
    fireEvent.click(screen.getByRole("button", { name: "common:add" }));
    await waitFor(() => expect(adapters.createInstitution.mock.calls[0][0]).toBe("New"));
  });
});
