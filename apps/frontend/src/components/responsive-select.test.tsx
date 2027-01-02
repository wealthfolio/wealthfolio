import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ResponsiveSelect } from "@wealthfolio/ui/components/ui/responsive-select";

const options = [
  { value: "cash", label: "Cash" },
  { value: "bonds", label: "Bonds" },
];

describe("ResponsiveSelect on a phone", () => {
  it("announces its trigger as a combobox that opens a dialog", () => {
    render(
      <ResponsiveSelect
        displayMode="mobile"
        aria-label="Account type"
        sheetTitle="Account type"
        options={options}
        value="cash"
        onValueChange={vi.fn()}
      />,
    );
    const trigger = screen.getByRole("combobox", { name: "Account type" });
    expect(trigger).toHaveAttribute("aria-haspopup", "dialog");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
  });

  it("draws its trigger as a field, not as an outline button", () => {
    render(
      <ResponsiveSelect
        displayMode="mobile"
        aria-label="Account type"
        sheetTitle="Account type"
        options={options}
        value="cash"
        onValueChange={vi.fn()}
      />,
    );
    const classes = screen.getByRole("combobox", { name: "Account type" }).className.split(" ");
    expect(classes).toEqual(
      expect.arrayContaining([
        "border-(color:--field-border)",
        "bg-input-bg",
        "dark:bg-input/30",
        "shadow-(--field-glow)",
      ]),
    );
    expect(classes).not.toContain("bg-(--button-outline-bg)");
    expect(classes).not.toContain("shadow-(--button-outline-shadow)");
  });

  it("renders trailing labels, separators, and disabled options in the phone sheet", () => {
    const onValueChange = vi.fn();
    render(
      <ResponsiveSelect
        displayMode="mobile"
        aria-label="Destination"
        sheetTitle="Where should Questrade RRSP go?"
        options={[
          { value: "acc-1", label: "My RRSP" },
          {
            value: "acc-2",
            label: "Joint account",
            trailingLabel: "Already syncing",
            disabled: true,
          },
          { value: "new", label: "New account", separatorBefore: true },
        ]}
        value=""
        placeholder="Choose account"
        onValueChange={onValueChange}
      />,
    );

    fireEvent.click(screen.getByRole("combobox", { name: "Destination" }));
    expect(screen.getByText("Where should Questrade RRSP go?")).toBeInTheDocument();
    expect(screen.getByText("Already syncing")).toBeInTheDocument();
    expect(screen.getByRole("separator")).toBeInTheDocument();

    const disabledBtn = screen.getByRole("button", { name: /Joint account/ });
    expect(disabledBtn).toBeDisabled();
    fireEvent.click(disabledBtn);
    expect(onValueChange).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "New account" }));
    expect(onValueChange).toHaveBeenCalledWith("new");
  });
});
