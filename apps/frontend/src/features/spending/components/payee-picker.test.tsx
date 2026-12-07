import { render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { Sheet, SheetContent, SheetNavigation, SheetTitle } from "@wealthfolio/ui";
import type { ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";

import { PayeePopover } from "./payee-picker";

const mocks = vi.hoisted(() => ({ phone: false, count: 2 }));
vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  useIsMobileViewport: () => mocks.phone,
}));
vi.mock("../adapters/payees", () => ({
  listPayees: () =>
    Promise.resolve(
      Array.from({ length: mocks.count }, (_, index) => ({
        id: `p-${index}`,
        name: `Payee ${String(index).padStart(3, "0")}`,
        mergedIds: [],
      })),
    ),
}));
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

const onSelect = vi.fn();

const picker = <PayeePopover onSelect={onSelect} trigger={<button type="button">Open</button>} />;

function renderPicker(ui = picker) {
  const client = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  render(ui, { wrapper });
  return userEvent.setup();
}

const HINT = "More payees match. Type to narrow the list.";

beforeEach(() => {
  vi.clearAllMocks();
  mocks.phone = false;
  mocks.count = 2;
});

it("says to type when more payees match than it lists", async () => {
  mocks.count = 101;
  const user = renderPicker();
  await user.click(screen.getByRole("button", { name: "Open" }));
  // Above the list, so it shows without scrolling to the end.
  expect(screen.getByRole("listbox")).not.toContainElement(await screen.findByText(HINT));
  expect(screen.getAllByRole("option")).toHaveLength(100);
  expect(screen.queryByText("Payee 100")).not.toBeInTheDocument();

  await user.type(screen.getByPlaceholderText("Search payees"), "payee 10");
  await waitFor(() => expect(screen.queryByText(HINT)).not.toBeInTheDocument());
  expect(screen.getByText("Payee 100")).toBeInTheDocument();
});

it("has no hint when every match is listed", async () => {
  mocks.count = 100;
  const user = renderPicker();
  await user.click(screen.getByRole("button", { name: "Open" }));
  expect(await screen.findByText("Payee 099")).toBeInTheDocument();
  expect(screen.queryByText(HINT)).not.toBeInTheDocument();
});

it("opens as a titled sheet on phones, and closes on a choice", async () => {
  mocks.phone = true;
  const user = renderPicker();
  await user.click(screen.getByRole("button", { name: "Open" }));
  const sheet = within(await screen.findByRole("dialog", { name: "Select a payee" }));
  await user.click(await sheet.findByText("Payee 001"));
  expect(onSelect).toHaveBeenCalledExactlyOnceWith({ id: "p-1" });
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
});

it("stays a popover on wider screens", async () => {
  const user = renderPicker();
  await user.click(screen.getByRole("button", { name: "Open" }));
  expect(await screen.findByText("Payee 001")).toBeInTheDocument();
  expect(screen.queryByRole("dialog", { name: "Select a payee" })).not.toBeInTheDocument();
});

it("opens as a screen of a phone form's sheet, not as a second sheet", async () => {
  const user = renderPicker(
    <Sheet open>
      <SheetContent side="bottom">
        <SheetNavigation>
          <SheetTitle>Add expense</SheetTitle>
          {picker}
        </SheetNavigation>
      </SheetContent>
    </Sheet>,
  );
  await user.click(screen.getByRole("button", { name: "Open" }));
  const screenDialog = await screen.findByRole("dialog", { name: "Select a payee" });
  expect(document.querySelectorAll('[data-slot="sheet-content"]')).toHaveLength(1);
  await user.click(await within(screenDialog).findByText("Payee 001"));
  expect(onSelect).toHaveBeenCalledExactlyOnceWith({ id: "p-1" });
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Select a payee" })).not.toBeInTheDocument(),
  );
});
