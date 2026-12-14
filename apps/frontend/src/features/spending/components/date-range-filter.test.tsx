import { render, screen, fireEvent, within } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import type { DateRange } from "react-day-picker";
import { describe, expect, it, vi } from "vitest";
import { DateRangeFilter } from "./date-range-filter";

// Role queries scan the open calendar, so on shared CI runners a test can
// exceed the default 5s.
describe("DateRangeFilter", { timeout: 15_000 }, () => {
  it("shows and clears to-only ranges", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <DateRangeFilter value={{ from: undefined, to: new Date(2026, 5, 4) }} onChange={onChange} />,
    );

    expect(screen.getByText("Until Jun 4, 2026")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("button", { name: "All Time" }));
    expect(onChange).toHaveBeenCalledWith(undefined);
  });

  it("applies presets directly and shows the selection on the filter", async () => {
    vi.setSystemTime(new Date(2026, 11, 3, 12));
    try {
      const user = userEvent.setup();
      const onChange = vi.fn<(range: DateRange | undefined) => void>();
      function ControlledFilter() {
        const [value, setValue] = useState<DateRange>();
        return (
          <DateRangeFilter
            value={value}
            onChange={(range) => {
              onChange(range);
              setValue(range);
            }}
          />
        );
      }
      render(<ControlledFilter />);

      await user.click(screen.getByRole("button", { name: "Date" }));
      const options = within(screen.getByRole("group", { name: "Select dates" }));
      const optionButtons = options.getAllByRole("button");
      expect(optionButtons.map((button) => button.textContent)).toEqual([
        "All Time",
        "Last 7 days",
        "This month",
        "Last month",
        "Last 3 Months",
        "Year to Date",
      ]);
      expect(optionButtons[0]).toHaveAttribute("aria-pressed", "true");
      const apply = screen.getByRole("button", { name: "Apply" });
      expect(apply.parentElement?.querySelectorAll("button")).toHaveLength(2);
      expect(screen.getByRole("button", { name: "Cancel" }).parentElement).toBe(
        apply.parentElement,
      );
      expect(screen.getByRole("textbox", { name: "Start date" })).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "Last 7 days" }));
      expect(onChange).toHaveBeenLastCalledWith({
        from: new Date(2026, 10, 27),
        to: new Date(2026, 11, 3),
      });
      await user.click(screen.getByRole("button", { name: "Date Last 7 days" }));
      await user.click(screen.getByRole("button", { name: "Last 3 Months" }));
      expect(onChange).toHaveBeenLastCalledWith({
        from: new Date(2026, 9, 1),
        to: new Date(2026, 11, 3),
      });
      const trigger = screen.getByRole("button", { name: "Date Last 3 Months" });
      expect(trigger).toHaveAttribute("aria-expanded", "false");

      await user.click(trigger);
      expect(screen.getByRole("textbox", { name: "Start date" })).toHaveValue("10/01/2026");
      expect(screen.getByRole("textbox", { name: "End date" })).toHaveValue("12/03/2026");
      expect(
        screen.getByRole("button", { name: "Last 3 Months", pressed: true }),
      ).toBeInTheDocument();
      const customTab = screen.getByRole("tab", { name: "Custom", selected: true });
      await user.click(screen.getByRole("tab", { name: "Month" }));
      expect(screen.queryByRole("textbox", { name: "Start date" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Apply" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Last 3 Months", pressed: true })).toBeVisible();
      await user.click(customTab);
      expect(screen.getAllByRole("grid")).toHaveLength(2);
      expect(screen.getByRole("textbox", { name: "Start date" })).toHaveValue("10/01/2026");
      expect(onChange).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("can browse and stage a whole month from Month", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<DateRangeFilter value={undefined} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("tab", { name: "Month" }));
    await user.click(screen.getByRole("button", { name: /^\d{4}\s*Choose year$/ }));
    await user.click(screen.getByRole("button", { name: "Previous decade" }));
    await user.click(screen.getByRole("button", { name: "2018" }));
    await user.click(screen.getByRole("button", { name: "March 2018" }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Start date" })).toHaveValue("03/01/2018");
    expect(screen.getByRole("textbox", { name: "End date" })).toHaveValue("03/31/2018");
    expect(screen.getAllByRole("grid")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onChange).toHaveBeenCalledWith({
      from: new Date(2018, 2, 1),
      to: new Date(2018, 2, 31),
    });
  });

  it("can stage a whole year from Year", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<DateRangeFilter value={undefined} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: "Date" }));
    await user.click(screen.getByRole("tab", { name: "Year" }));
    const year = new Date().getFullYear();
    await user.click(screen.getByRole("button", { name: String(year) }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Start date" })).toHaveValue(`01/01/${year}`);
    expect(screen.getByRole("textbox", { name: "End date" })).toHaveValue(`12/31/${year}`);
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onChange).toHaveBeenCalledWith({
      from: new Date(year, 0, 1),
      to: new Date(year, 11, 31),
    });
  });

  it("retains invalid text while browsing and replaces it when a whole period is picked", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <DateRangeFilter
        value={{ from: new Date(2026, 2, 1), to: new Date(2026, 2, 31) }}
        onChange={onChange}
      />,
    );

    await user.click(screen.getByRole("button", { name: /Date/ }));
    const start = screen.getByRole("textbox", { name: "Start date" });
    const month = screen.getByRole("tab", { name: "Month" });
    const apply = () => screen.getByRole("button", { name: "Apply" });
    fireEvent.change(start, { target: { value: "invalid" } });
    await user.click(month);
    await user.click(screen.getByRole("tab", { name: "Custom" }));
    expect(start).toHaveValue("invalid");
    expect(apply()).toBeDisabled();

    await user.click(month);
    await user.click(screen.getByRole("button", { name: "March 2026" }));
    expect(screen.getByRole("textbox", { name: "Start date" })).toHaveValue("03/01/2026");
    expect(apply()).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("keeps a custom range with its start only", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<DateRangeFilter value={undefined} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: /Date/ }));
    fireEvent.change(screen.getByLabelText("Start date"), { target: { value: "2025-06-10" } });
    expect(onChange).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onChange).toHaveBeenCalledWith({ from: new Date(2025, 5, 10), to: undefined });
  });

  it("targets the active field when choosing dates from the shared calendar", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <DateRangeFilter
        value={{ from: new Date(2026, 2, 1), to: new Date(2026, 2, 31) }}
        onChange={onChange}
      />,
    );
    await user.click(screen.getByRole("button", { name: /Date/ }));

    const start = screen.getByRole("textbox", { name: "Start date" });
    const end = screen.getByRole("textbox", { name: "End date" });
    await user.click(start);
    await user.click(screen.getByRole("button", { name: /March 5, 2026/ }));
    expect(start).toHaveValue("03/05/2026");
    expect(end).toHaveValue("03/31/2026");

    await user.click(end);
    await user.click(screen.getByRole("button", { name: /March 2, 2026/ }));
    expect(start).toHaveValue("03/05/2026");
    expect(end).toHaveValue("03/02/2026");
    expect(screen.getByRole("alert")).toHaveTextContent("The start date is after the end date.");
    expect(screen.getByRole("button", { name: "Apply" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: /March 28, 2026/ }));
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onChange).toHaveBeenCalledWith({
      from: new Date(2026, 2, 5),
      to: new Date(2026, 2, 28),
    });
  });

  it("shows the range in the formatting region's words, with both years when they differ", () => {
    vi.setSystemTime(new Date(2026, 11, 3, 12));
    try {
      const { rerender } = render(
        <DateRangeFilter
          value={{ from: new Date(2026, 2, 3), to: new Date(2026, 2, 17) }}
          onChange={vi.fn()}
        />,
      );
      expect(screen.getByText("Mar 3 – 17")).toBeInTheDocument();

      rerender(
        <DateRangeFilter
          value={{ from: new Date(2025, 11, 20), to: new Date(2026, 0, 5) }}
          onChange={vi.fn()}
        />,
      );
      expect(screen.getByText("Dec 20, 2025 – Jan 5, 2026")).toBeInTheDocument();

      rerender(
        <DateRangeFilter
          value={{ from: new Date(2025, 2, 3), to: new Date(2025, 2, 17) }}
          onChange={vi.fn()}
        />,
      );
      expect(screen.getByText("Mar 3 – 17, 2025")).toBeInTheDocument();

      rerender(<DateRangeFilter value={{ from: new Date(2025, 5, 10) }} onChange={vi.fn()} />);
      expect(screen.getByText("From Jun 10, 2025").tagName).toBe("BDI");
    } finally {
      vi.useRealTimers();
    }
  });
});
