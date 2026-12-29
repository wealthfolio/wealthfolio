import { fireEvent, render, screen, waitFor, within } from "@/test/render";
import type { Account } from "@/lib/types";
import { describe, expect, it, vi } from "vitest";
import { AccountOrderDialog } from "./account-order-dialog";

vi.mock("@/adapters", () => ({
  getEntityImage: vi.fn().mockResolvedValue(null),
  isWeb: true,
  isTauri: false,
  isDesktop: false,
}));
vi.mock("react-i18next", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-i18next")>()),
  useTranslation: () => ({
    t: (key: string, values?: { name?: string }) => (values?.name ? `${key} ${values.name}` : key),
  }),
}));

const accounts = ["First", "Second", "Third"].map(
  (name) => ({ id: name.toLowerCase(), name, accountType: "CASH" }) as Account,
);
const names = () =>
  within(screen.getByRole("list"))
    .getAllByRole("listitem")
    .map((row) => row.textContent);
const move = (direction: "up" | "down", name: string) =>
  screen.getByRole("button", { name: `settings:market_data_page.move_${direction} ${name}` });

describe("AccountOrderDialog", () => {
  it("moves accounts with the buttons and saves once, on Done", async () => {
    const onSave = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(
      <AccountOrderDialog
        accounts={accounts}
        brokerLogos={new Map()}
        onSave={onSave}
        onClose={onClose}
      />,
    );
    expect(move("up", "First")).toBeDisabled();
    expect(move("down", "Third")).toBeDisabled();

    fireEvent.click(move("up", "Third"));
    fireEvent.click(move("down", "First"));
    expect(names()).toEqual(["Third", "First", "Second"]);
    expect(onSave).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "activity:done" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(onSave.mock.calls).toEqual([[["third", "first", "second"]]]);
  });

  it("stays open with the new order when saving fails", async () => {
    const onSave = vi.fn().mockRejectedValue(new Error("failed"));
    const onClose = vi.fn();
    render(
      <AccountOrderDialog
        accounts={accounts}
        brokerLogos={new Map()}
        onSave={onSave}
        onClose={onClose}
      />,
    );
    fireEvent.click(move("down", "First"));
    const done = screen.getByRole("button", { name: "activity:done" });
    fireEvent.click(done);
    await waitFor(() => expect(done).toBeEnabled());
    expect(onClose).not.toHaveBeenCalled();
    expect(names()).toEqual(["Second", "First", "Third"]);
  });
});
