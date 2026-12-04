import { render, screen, fireEvent } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { vi, describe, it, expect } from "vitest";
import { DatePeriodPicker } from "./date-period-picker";

function setup(customRange?: { from: Date; to: Date }, customMonth: string | null = null) {
  const onCustomMonthChange = vi.fn();
  const onCustomRangeChange = vi.fn();
  render(
    <DatePeriodPicker
      customMonth={customMonth}
      customRange={customRange}
      maxMonth="2026-08"
      onCustomMonthChange={onCustomMonthChange}
      onCustomRangeChange={onCustomRangeChange}
    />,
  );
  return { user: userEvent.setup(), onCustomMonthChange, onCustomRangeChange };
}

const range = { from: new Date(2025, 0, 1), to: new Date(2025, 11, 31) };
const open = async (user: ReturnType<typeof userEvent.setup>) =>
  user.click(screen.getByRole("button", { name: "Select dates" }));
const day = (name: string) => screen.getByRole("button", { name: new RegExp(`(^|\\s)${name}`) });

// Role queries scan the open calendar, so on shared CI runners a test can
// exceed the default 5s.
describe("DatePeriodPicker", { timeout: 15_000 }, () => {
  it("offers configured presets with the default calendar layout", async () => {
    const user = userEvent.setup();
    const onPresetSelect = vi.fn();
    render(
      <DatePeriodPicker
        customMonth={null}
        onCustomMonthChange={vi.fn()}
        presetIds={["lastMonth", "all"]}
        onPresetSelect={onPresetSelect}
      />,
    );
    await user.click(screen.getByRole("button", { name: /Select dates/ }));
    expect(screen.queryByRole("button", { name: "Month or year" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Last month" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "All Time" }));
    expect(onPresetSelect).toHaveBeenCalledWith("all", undefined);
  });

  it("selects a completed year from the decades, and clears the year", async () => {
    const user = userEvent.setup();
    const onYear = vi.fn();
    const onMonth = vi.fn();
    render(
      <DatePeriodPicker
        customMonth={null}
        customYear={2025}
        maxYear={2025}
        maxMonth="2026-08"
        onCustomMonthChange={onMonth}
        onCustomYearChange={onYear}
      />,
    );
    await open(user);
    expect(screen.getByRole("button", { name: "2025" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "2026" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Previous decade" }));
    await user.click(screen.getByRole("button", { name: "2016" }));
    expect(onYear).toHaveBeenCalledWith(2016);
    expect(onMonth).not.toHaveBeenCalled();
    await open(user);
    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(onYear).toHaveBeenLastCalledWith(null);
  });

  it("stops the years at 1970", async () => {
    const user = userEvent.setup();
    render(
      <DatePeriodPicker
        customMonth={null}
        customYear={1975}
        maxYear={2025}
        onCustomMonthChange={vi.fn()}
        onCustomYearChange={vi.fn()}
      />,
    );
    await open(user);
    expect(screen.getByRole("button", { name: "1970" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "1969" })).toBeDisabled();
  });

  it("shows the selected period on the picker and restores focus after browsing", async () => {
    const user = userEvent.setup();
    render(
      <DatePeriodPicker
        customMonth={null}
        customYear={2025}
        maxYear={2025}
        maxMonth="2026-08"
        onCustomMonthChange={vi.fn()}
        onCustomYearChange={vi.fn()}
        selectionLabel="2025"
      />,
    );
    const trigger = screen.getByRole("button", { name: "2025, Select dates" });
    await user.click(trigger);
    expect(screen.queryByRole("button", { name: "Previous period" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(trigger).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Previous period" })).not.toBeInTheDocument();
  });

  it("browses months within the selected year when switching modes", async () => {
    const user = userEvent.setup();
    const onMonth = vi.fn();
    render(
      <DatePeriodPicker
        customMonth={null}
        customYear={2024}
        maxYear={2025}
        maxMonth="2026-08"
        onCustomMonthChange={onMonth}
        onCustomYearChange={vi.fn()}
      />,
    );
    await open(user);
    await user.click(screen.getByRole("button", { name: /^Month$/ }));
    expect(screen.getByRole("button", { name: "January 2024" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    await user.click(screen.getByRole("button", { name: "February 2024" }));
    expect(onMonth).toHaveBeenCalledWith("2024-02");
  });

  it("selects a month in one click, months after the last one being disabled", async () => {
    const { user, onCustomMonthChange } = setup();
    await open(user);
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Choose custom dates" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "September 2026" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "July 2026" }));
    expect(onCustomMonthChange).toHaveBeenCalledWith("2026-07");
    expect(screen.queryByRole("button", { name: "Choose custom dates" })).not.toBeInTheDocument();
  });

  it("climbs from the months to the years and the decades to reach an old month", async () => {
    const { user, onCustomMonthChange } = setup();
    await open(user);
    await user.click(screen.getByRole("button", { name: /^2026\s*Choose year$/ }));
    await user.click(screen.getByRole("button", { name: /^2020–2029\s*Choose decade$/ }));
    await user.click(screen.getByRole("button", { name: "1990–1999" }));
    await user.click(screen.getByRole("button", { name: "1994" }));
    await user.click(screen.getByRole("button", { name: "March 1994" }));
    expect(onCustomMonthChange).toHaveBeenCalledWith("1994-03");
  });

  it("keeps tab navigation and restores grid focus after choosing a year with Enter", async () => {
    const user = userEvent.setup();
    const onMonth = vi.fn();
    render(
      <DatePeriodPicker
        layout="tabs"
        customMonth={null}
        maxMonth="2026-08"
        maxYear={2025}
        onCustomMonthChange={onMonth}
        onCustomYearChange={vi.fn()}
        onCustomRangeChange={vi.fn()}
      />,
    );
    await open(user);
    const monthTab = screen.getByRole("tab", { name: "Month" });
    await user.click(monthTab);
    expect(monthTab).toHaveFocus();

    screen.getByRole("button", { name: /^2026\s*Choose year$/ }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "2026" })).toHaveFocus();
    await user.keyboard("{ArrowLeft}{ArrowLeft}{Enter}");
    expect(screen.getByRole("button", { name: "August 2024" })).toHaveFocus();
    await user.keyboard("{ArrowRight}{Enter}");
    expect(onMonth).toHaveBeenCalledWith("2024-09");
  });

  it("picks a custom range in two clicks over two months, applied with Apply", async () => {
    const { user, onCustomRangeChange } = setup(range);
    await open(user);
    expect(
      screen.getByRole("button", { name: /^January 2025\s*Choose month$/ }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^February 2025\s*Choose month$/ }),
    ).toBeInTheDocument();
    await user.click(day("January 10, 2025"));
    await user.click(day("February 20, 2025"));
    expect(screen.getByLabelText("End date")).toHaveValue("02/20/2025");
    expect(onCustomRangeChange).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onCustomRangeChange).toHaveBeenCalledWith({
      from: new Date(2025, 0, 10),
      to: new Date(2025, 1, 20),
    });
    expect(screen.queryByRole("grid")).not.toBeInTheDocument();
  });

  it("drops the edits on Cancel", async () => {
    const { user, onCustomRangeChange } = setup(range);
    await open(user);
    await user.click(day("January 10, 2025"));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCustomRangeChange).not.toHaveBeenCalled();
    await open(user);
    expect(screen.getByLabelText("Start date")).toHaveValue("01/01/2025");
  });

  it("opens the months of the second calendar from its title", async () => {
    const { user } = setup(range);
    await open(user);
    await user.click(screen.getByRole("button", { name: /^February 2025\s*Choose month$/ }));
    await user.click(screen.getByRole("button", { name: "June 2025" }));
    expect(screen.getAllByRole("grid")).toHaveLength(2);
    expect(day("June 15, 2025")).toBeInTheDocument();
  });

  it("enables Apply once both typed dates are complete and in order, a single day included", async () => {
    const { user, onCustomRangeChange } = setup();
    await open(user);
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    const apply = () => screen.getByRole("button", { name: "Apply" });
    fireEvent.change(screen.getByLabelText("Start date"), { target: { value: "2025-06-10" } });
    expect(screen.getByLabelText("Start date")).toHaveValue("06/10/2025");
    expect(apply()).toBeDisabled();
    fireEvent.change(screen.getByLabelText("End date"), { target: { value: "2025-06-09" } });
    expect(screen.getByLabelText("End date")).toHaveAttribute("aria-invalid", "true");
    expect(apply()).toBeDisabled();
    fireEvent.change(screen.getByLabelText("End date"), { target: { value: "2025-06-10" } });
    await user.click(apply());
    expect(onCustomRangeChange).toHaveBeenCalledWith({
      from: new Date(2025, 5, 10),
      to: new Date(2025, 5, 10),
    });
  });

  it("applies with Enter once both dates are typed, moving from Start to End before", async () => {
    const { user, onCustomRangeChange } = setup();
    await open(user);
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    await user.click(screen.getByLabelText("Start date"));
    await user.keyboard("06102025{Enter}");
    expect(screen.getByLabelText("End date")).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onCustomRangeChange).not.toHaveBeenCalled();
    await user.keyboard("06202025{Enter}");
    expect(onCustomRangeChange).toHaveBeenCalledWith({
      from: new Date(2025, 5, 10),
      to: new Date(2025, 5, 20),
    });
    expect(screen.queryByRole("grid")).not.toBeInTheDocument();
  });

  it("applies a start date alone with Enter when the range may stay open", async () => {
    const user = userEvent.setup();
    const onCustomRangeChange = vi.fn();
    render(
      <DatePeriodPicker
        customMonth={null}
        onCustomMonthChange={vi.fn()}
        onCustomRangeChange={onCustomRangeChange}
        allowOpenEnded
      />,
    );
    await open(user);
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    await user.click(screen.getByLabelText("Start date"));
    await user.keyboard("06102025");
    // An Enter that confirms an input method composition leaves the picker open.
    fireEvent.keyDown(screen.getByLabelText("Start date"), { key: "Enter", isComposing: true });
    expect(onCustomRangeChange).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(onCustomRangeChange).toHaveBeenCalledWith({
      from: new Date(2025, 5, 10),
      to: undefined,
    });
  });

  it("enables Apply on the restored dates after leaving a half-typed date for the months", async () => {
    const { user, onCustomRangeChange } = setup(range);
    await open(user);
    await user.tripleClick(screen.getByLabelText("Start date"));
    await user.keyboard("0601");
    expect(screen.getByRole("button", { name: "Apply" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Choose a month" }));
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    expect(screen.getByLabelText("Start date")).toHaveValue("01/01/2025");
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(onCustomRangeChange).toHaveBeenCalledWith(range);
  });

  it("reopens the active range in its fields, and keeps it when switching to the months and back", async () => {
    const { user } = setup(range);
    await open(user);
    expect(screen.getByLabelText("Start date")).toHaveValue("01/01/2025");
    expect(screen.getByLabelText("End date")).toHaveValue("12/31/2025");
    await user.click(screen.getByRole("button", { name: "Choose a month" }));
    expect(screen.queryByRole("button", { name: "Choose a month" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    expect(screen.getByLabelText("Start date")).toHaveValue("01/01/2025");
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
  });

  it.each([false, true])(
    "uses late history to seed Custom (already open: %s)",
    async (openCustom) => {
      const user = userEvent.setup();
      const onCustomRangeChange = vi.fn();
      const props = {
        layout: "tabs" as const,
        customMonth: null,
        onCustomRangeChange,
        onCustomMonthChange: vi.fn(),
      };
      const { rerender } = render(
        <DatePeriodPicker {...props} initialCustomRange={{ from: undefined, to: range.to }} />,
      );
      await open(user);
      const custom = screen.getByRole("tab", { name: "Custom" });
      if (openCustom) {
        await user.click(custom);
        expect(screen.getByRole("button", { name: "Apply" })).toBeDisabled();
        await user.click(screen.getByLabelText("Start date"));
      }
      rerender(<DatePeriodPicker {...props} initialCustomRange={range} />);
      if (!openCustom) await user.click(custom);
      const start = screen.getByLabelText("Start date");
      expect(start).toHaveValue("01/01/2025");
      if (openCustom) expect(start).toHaveFocus();
      await user.click(screen.getByRole("button", { name: "Apply" }));
      expect(onCustomRangeChange).toHaveBeenCalledWith(range);
    },
  );

  it("preserves a partially typed date when late history arrives", async () => {
    const user = userEvent.setup();
    const props = {
      layout: "tabs" as const,
      customMonth: null,
      onCustomMonthChange: vi.fn(),
      onCustomRangeChange: vi.fn(),
    };
    const { rerender } = render(
      <DatePeriodPicker {...props} initialCustomRange={{ from: undefined, to: range.to }} />,
    );
    await open(user);
    await user.click(screen.getByRole("tab", { name: "Custom" }));
    const start = screen.getByLabelText("Start date");
    await user.type(start, "02");
    rerender(<DatePeriodPicker {...props} initialCustomRange={range} />);
    expect(start).toHaveValue("02");
    expect(start).toHaveFocus();
    expect(screen.getByRole("button", { name: "Apply" })).toBeDisabled();
  });

  it("clears the active custom range", async () => {
    const { user, onCustomRangeChange, onCustomMonthChange } = setup(range);
    await open(user);
    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(onCustomRangeChange).toHaveBeenCalledWith(undefined);
    expect(onCustomMonthChange).not.toHaveBeenCalled();
  });

  it("seeds range fields from a selected month", async () => {
    const { user } = setup(undefined, "2024-02");
    await open(user);
    expect(screen.getByRole("button", { name: "February 2024" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    expect(screen.getByLabelText("Start date")).toHaveValue("02/01/2024");
    expect(screen.getByLabelText("End date")).toHaveValue("02/29/2024");
  });
});
