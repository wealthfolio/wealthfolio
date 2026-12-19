import { parseDate } from "@internationalized/date";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DatePickerInput, FormattingProvider } from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";

async function openCalendar(props: Partial<Parameters<typeof DatePickerInput>[0]> = {}) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <FormattingProvider locale="en-US" uiLocale="en">
      <DatePickerInput value="2026-08-18" onChange={onChange} {...props} />
    </FormattingProvider>,
  );
  await user.click(screen.getByRole("button", { name: /Pick a date/ }));
  const dialog = await screen.findByRole("dialog");
  return { user, onChange, dialog };
}

describe("calendar drill-down", () => {
  it("shows the year's months from the title, then that month's days without selecting", async () => {
    const { user, onChange, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));

    const months = within(dialog).getByRole("group", { name: "2026" });
    expect(within(months).getAllByRole("button")).toHaveLength(12);
    expect(within(months).getByRole("button", { name: "August 2026" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await user.click(within(months).getByRole("button", { name: "March 2026" }));

    expect(within(dialog).getByRole("button", { name: /March 2026/ })).toBeInTheDocument();
    expect(within(dialog).getByRole("grid")).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("lays the years out in three columns, which the arrow keys follow", async () => {
    const { user, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    await user.click(within(dialog).getByRole("button", { name: /^2026/ }));
    expect(within(dialog).getByRole("button", { name: "2026" })).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(within(dialog).getByRole("button", { name: "2029" })).toHaveFocus();
  });

  it("shows the century's decades by their first year from the decade title, then that decade's years", async () => {
    const { user, onChange, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    await user.click(within(dialog).getByRole("button", { name: /^2026/ }));
    await user.click(within(dialog).getByRole("button", { name: /^2020–2029\s*Choose decade$/ }));

    // Titled by the first year of its first and last decades, as BoursoBank does.
    expect(within(dialog).getByText("2000–2090")).toBeInTheDocument();
    const decades = within(dialog).getByRole("group", { name: "2000–2090" });
    expect(
      within(decades)
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual([
      "1990",
      "2000",
      "2010",
      "2020",
      "2030",
      "2040",
      "2050",
      "2060",
      "2070",
      "2080",
      "2090",
      "2100",
    ]);
    expect(within(decades).getByRole("button", { name: "1990–1999" })).toHaveClass(
      "text-secondary",
    );
    expect(within(decades).getByRole("button", { name: "2100–2109" })).toHaveClass(
      "text-secondary",
    );
    expect(within(decades).getByRole("button", { name: "2020–2029" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    // The century title steps no higher.
    expect(within(dialog).queryByRole("button", { name: /2000–2090/ })).not.toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Previous century" }));
    expect(within(dialog).getByRole("group", { name: "1900–1990" })).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "1980–1989" }));
    expect(within(dialog).getByRole("group", { name: "1980–1989" })).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("shows the decade with a greyed year either side, and steps by ten years", async () => {
    const { user, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    await user.click(within(dialog).getByRole("button", { name: /^2026/ }));

    const years = within(dialog).getByRole("group", { name: /^2020\s*–\s*2029$/ });
    const labels = within(years)
      .getAllByRole("button")
      .map((button) => button.textContent);
    expect(labels).toEqual([
      "2019",
      "2020",
      "2021",
      "2022",
      "2023",
      "2024",
      "2025",
      "2026",
      "2027",
      "2028",
      "2029",
      "2030",
    ]);
    expect(within(years).getByRole("button", { name: "2019" })).toHaveClass("text-secondary");
    expect(within(years).getByRole("button", { name: "2030" })).toHaveClass("text-secondary");
    await user.click(within(dialog).getByRole("button", { name: "Next decade" }));
    expect(within(dialog).getByRole("group", { name: /^2030\s*–\s*2039$/ })).toBeInTheDocument();

    await user.click(
      within(dialog)
        .getByRole("group", { name: /^2030\s*–\s*2039$/ })
        .querySelector("button:nth-child(4)")!,
    );
    expect(within(dialog).getByRole("group", { name: "2032" })).toBeInTheDocument();
  });

  it("steps the month view by a year", async () => {
    const { user, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    await user.click(within(dialog).getByRole("button", { name: "Previous year" }));

    expect(within(dialog).getByRole("group", { name: "2025" })).toBeInTheDocument();
  });

  it("disables months and years outside the bounds", async () => {
    const { user, dialog } = await openCalendar({
      minValue: parseDate("2024-03-15"),
      maxValue: parseDate("2026-09-10"),
    });

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    expect(within(dialog).getByRole("button", { name: "September 2026" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "October 2026" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Next year" })).toBeDisabled();

    await user.click(within(dialog).getByRole("button", { name: /^2026/ }));
    const years = within(dialog).getByRole("group", { name: /^2020\s*–\s*2029$/ });
    expect(within(years).getByRole("button", { name: "2023" })).toBeDisabled();
    expect(within(years).getByRole("button", { name: "2024" })).toBeEnabled();
    expect(within(years).getByRole("button", { name: "2027" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Previous decade" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Next decade" })).toBeDisabled();
  });

  it("goes back to the days on Escape without closing", async () => {
    const { user, dialog } = await openCalendar();

    await user.click(within(dialog).getByRole("button", { name: /August 2026/ }));
    await user.keyboard("{Escape}");

    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(within(dialog).getByRole("grid")).toBeInTheDocument();
  });

  it("moves between months with the arrow keys, mirrored right-to-left", async () => {
    document.documentElement.dir = "rtl";
    const user = userEvent.setup();
    render(
      <FormattingProvider locale="en-US" uiLocale="ar">
        <DatePickerInput value="2026-08-18" onChange={vi.fn()} />
      </FormattingProvider>,
    );
    try {
      await user.click(screen.getByRole("button", { name: /Pick a date/ }));
      const dialog = await screen.findByRole("dialog");
      const title = within(dialog).getAllByRole("button")[1];
      await user.click(title);

      const months = within(dialog).getByRole("group");
      const buttons = within(months).getAllByRole("button");
      expect(buttons[7]).toHaveFocus();

      await user.keyboard("{ArrowLeft}");
      expect(buttons[8]).toHaveFocus();
      await user.keyboard("{ArrowDown}");
      expect(buttons[11]).toHaveFocus();
    } finally {
      document.documentElement.removeAttribute("dir");
    }
  });
});
