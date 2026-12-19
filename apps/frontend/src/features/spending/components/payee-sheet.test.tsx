import { render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import { PayeeSheet } from "./payee-sheet";

const mocks = vi.hoisted(() => ({ create: vi.fn(), success: vi.fn() }));
vi.mock("../adapters/payees", () => ({
  listPayees: () => Promise.resolve([{ id: "p-cafe", name: "Corner Cafe", mergedIds: ["p-old"] }]),
  listPayeeBrands: () => Promise.resolve([]),
  createPayee: mocks.create,
  updatePayee: vi.fn(),
  mergePayee: vi.fn(),
  deletePayee: vi.fn(),
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: mocks.success } }));

function renderSheet() {
  const onClose = vi.fn();
  const client = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MemoryRouter>{children}</MemoryRouter>
    </QueryClientProvider>
  );
  render(<PayeeSheet baseCurrency="USD" onClose={onClose} onMerge={vi.fn()} onDelete={vi.fn()} />, {
    wrapper,
  });
  return { onClose, user: userEvent.setup() };
}

async function add(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.type(screen.getByLabelText("Name"), name);
  await user.click(screen.getByRole("button", { name: "Add payee" }));
}

beforeEach(() => vi.clearAllMocks());

it("says which payee a merged payee's name went to", async () => {
  // The backend gives the payee the name's own payee was merged into.
  mocks.create.mockResolvedValue({ id: "p-cafe", name: "Corner Cafe" });
  const { onClose, user } = renderSheet();
  await add(user, "Old Cafe");
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(mocks.create.mock.lastCall?.[0]).toEqual({ name: "Old Cafe", icon: null, color: null });
  expect(mocks.success).toHaveBeenCalledExactlyOnceWith(
    "Old Cafe already belongs to Corner Cafe, so no payee was added.",
  );
});

it("says a new payee was saved", async () => {
  mocks.create.mockResolvedValue({ id: "p-new", name: "Bakery" });
  const { onClose, user } = renderSheet();
  await add(user, "Bakery");
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(mocks.success).toHaveBeenCalledExactlyOnceWith("Bakery saved");
});
