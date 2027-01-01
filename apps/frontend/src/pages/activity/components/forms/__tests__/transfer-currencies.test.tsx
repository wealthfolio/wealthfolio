import { fireEvent, render, screen, waitFor } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { TransferForm, transferFormSchema } from "../transfer-form";

vi.mock("@/hooks/use-settings", () => ({
  useSettings: () => ({ data: { baseCurrency: "USD" } }),
}));

const accounts = [
  { value: "a", label: "Account A", currency: "USD" },
  { value: "b", label: "Account B", currency: "USD" },
];

beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.hasPointerCapture = vi.fn(() => false);
  Element.prototype.setPointerCapture = vi.fn();
  Element.prototype.releasePointerCapture = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

beforeEach(() => localStorage.clear());

describe("internal transfer currencies (real form)", () => {
  it.each([
    ["source", "HKD", "USD", true],
    ["destination", "USD", "HKD", true],
    ["neither", "USD", "USD", false],
  ])(
    "opens for an edited %s currency override",
    (_field, sourceCurrency, destinationCurrency, open) => {
      render(
        <TransferForm
          accounts={accounts}
          isEditing
          onSubmit={vi.fn()}
          defaultValues={{
            fromAccountId: "a",
            toAccountId: "b",
            currency: sourceCurrency,
            sourceCurrency,
            destinationCurrency,
          }}
        />,
      );
      expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
        "aria-expanded",
        String(open),
      );
    },
  );

  it.each([
    ["CAD", false],
    ["USD", true],
  ])(
    "compares USD-to-CAD transfer legs to their own accounts (destination %s)",
    (destinationCurrency, open) => {
      render(
        <TransferForm
          accounts={[accounts[0], { ...accounts[1], currency: "CAD" }]}
          isEditing
          onSubmit={vi.fn()}
          defaultValues={{
            fromAccountId: "a",
            toAccountId: "b",
            currency: "USD",
            sourceCurrency: "USD",
            destinationCurrency,
          }}
        />,
      );
      expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
        "aria-expanded",
        String(open),
      );
    },
  );

  it("does not open a new transfer when a prefilled source account changes currency", async () => {
    const user = userEvent.setup();
    render(
      <TransferForm
        accounts={[...accounts, { value: "c", label: "Account C", currency: "CAD" }]}
        onSubmit={vi.fn()}
        defaultValues={{ fromAccountId: "a", toAccountId: "b" }}
      />,
    );
    const advanced = screen.getByTestId("advanced-options-button");
    expect(advanced).toHaveAttribute("aria-expanded", "false");
    await user.click(screen.getByRole("combobox", { name: "From Account" }));
    await user.click(await screen.findByRole("option", { name: /Account C/ }));
    expect(advanced).toHaveAttribute("aria-expanded", "false");
  });

  it("edits an existing same-account FX conversion without rejecting its account", async () => {
    const onSubmit = vi.fn();
    const { container } = render(
      <TransferForm
        accounts={accounts}
        isEditing
        onSubmit={onSubmit}
        defaultValues={{
          fromAccountId: "a",
          toAccountId: "a",
          activityDate: new Date("2026-02-01T10:00:00Z"),
          transferMode: "cash",
          currency: "USD",
          sourceCurrency: "USD",
          destinationCurrency: "EUR",
          sourceAmount: 100,
          destinationAmount: 90,
          comment: "Corrected record",
        }}
      />,
    );
    expect(screen.getByRole("combobox", { name: "To Account" })).toHaveTextContent("Account A");
    fireEvent.submit(container.querySelector("form")!);
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      fromAccountId: "a",
      toAccountId: "a",
      activityDate: new Date("2026-02-01T10:00:00Z"),
      sourceAmount: 100,
      destinationAmount: 90,
      comment: "Corrected record",
    });
  });

  it("offers the same destination account and exposes currencies without opening advanced options", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const { container } = render(
      <TransferForm
        accounts={accounts}
        onSubmit={onSubmit}
        defaultValues={{ fromAccountId: "a" }}
      />,
    );
    await user.click(screen.getByRole("combobox", { name: "To Account" }));
    await user.click(await screen.findByRole("option", { name: /Account A/ }));
    expect(screen.getByRole("combobox", { name: "Source currency" })).toBeVisible();
    await user.click(screen.getByRole("combobox", { name: "Destination currency" }));
    await user.type(screen.getByPlaceholderText("Search currency..."), "EUR");
    await user.click(screen.getByRole("option", { name: /EUR/ }));
    fireEvent.change(screen.getByTestId("sent-amount-input"), { target: { value: "100" } });
    fireEvent.change(screen.getByTestId("received-amount-input"), { target: { value: "92" } });
    fireEvent.submit(container.querySelector("form")!);
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      fromAccountId: "a",
      toAccountId: "a",
      sourceCurrency: "USD",
      destinationCurrency: "EUR",
      sourceAmount: 100,
      destinationAmount: 92,
    });
  }, 15_000);

  it("accepts same-account cash FX but rejects same-currency and securities self-transfers", () => {
    const values = {
      fromAccountId: "a",
      toAccountId: "a",
      activityDate: new Date(),
      currency: "USD",
      sourceCurrency: "USD",
      destinationCurrency: "EUR",
      sourceAmount: 100,
      destinationAmount: 92,
    };
    expect(transferFormSchema.safeParse(values).success).toBe(true);
    expect(transferFormSchema.safeParse({ ...values, destinationCurrency: "USD" }).success).toBe(
      false,
    );
    expect(
      transferFormSchema.safeParse({
        ...values,
        transferMode: "securities",
        assetId: "AAPL",
        quantity: 1,
      }).success,
    ).toBe(false);
  });

  // Both real currency pickers can exceed the default 5s on shared CI runners.
  it("offers both cash currencies in advanced options", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const { container } = render(
      <TransferForm
        accounts={accounts}
        onSubmit={onSubmit}
        defaultValues={{ fromAccountId: "a", toAccountId: "b" }}
      />,
    );
    await user.click(screen.getByText(/Advanced.*Notes/i));
    expect(screen.getByRole("combobox", { name: "Source currency" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Destination currency" })).toBeInTheDocument();
    for (const name of ["Source currency", "Destination currency"]) {
      await user.click(screen.getByRole("combobox", { name }));
      await user.type(screen.getByPlaceholderText("Search currency..."), "HKD");
      await user.click(await screen.findByRole("option", { name: /HKD/ }));
    }
    fireEvent.change(screen.getByTestId("input-amount"), { target: { value: "1000" } });
    fireEvent.submit(container.querySelector("form")!);
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      sourceCurrency: "HKD",
      destinationCurrency: "HKD",
      sourceAmount: 1000,
      destinationAmount: 1000,
    });
  }, 15_000);

  it.each([
    [780, 100],
    [1_000_000_000, 1],
  ])(
    "preserves stored amounts %s → %s and currencies through late account loading",
    async (sourceAmount, destinationAmount) => {
      const onSubmit = vi.fn();
      const { container, rerender } = render(
        <TransferForm
          accounts={[]}
          isEditing
          onSubmit={onSubmit}
          defaultValues={{
            fromAccountId: "a",
            toAccountId: "b",
            currency: "HKD",
            sourceCurrency: "HKD",
            destinationCurrency: "USD",
            sourceAmount,
            destinationAmount,
          }}
        />,
      );
      rerender(<TransferForm accounts={accounts} isEditing onSubmit={onSubmit} />);
      fireEvent.submit(container.querySelector("form")!);
      await waitFor(() => expect(onSubmit).toHaveBeenCalled());
      expect(onSubmit.mock.calls[0][0]).toMatchObject({
        sourceCurrency: "HKD",
        destinationCurrency: "USD",
        sourceAmount,
        destinationAmount,
      });
    },
  );

  it("keeps cash amounts exact when the sent amount changes", async () => {
    const onSubmit = vi.fn();
    const { container } = render(
      <TransferForm
        accounts={accounts}
        isEditing
        onSubmit={onSubmit}
        defaultValues={{
          fromAccountId: "a",
          toAccountId: "b",
          currency: "HKD",
          sourceCurrency: "HKD",
          destinationCurrency: "USD",
          sourceAmount: 78_000_000,
          destinationAmount: 10_000_000,
        }}
      />,
    );
    fireEvent.change(screen.getByTestId("sent-amount-input"), {
      target: { value: "156000000" },
    });
    fireEvent.submit(container.querySelector("form")!);
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      sourceAmount: 156_000_000,
      destinationAmount: 20_000_000,
    });
  });
});
