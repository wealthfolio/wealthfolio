import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Calendar, DatePickerInput, FormattingProvider, MonthYearPicker } from "@wealthfolio/ui";
import { CalendarDate } from "@internationalized/date";
import { Calendar as PeriodCalendar } from "@wealthfolio/ui/components/ui/calendar-rac";
import { describe, expect, it, vi } from "vitest";
import { MonthSwitcher } from "../features/spending/components/month-switcher";

describe("calendar localization policy", () => {
  it.each([
    ["RO", "vineri, 10 iulie 2026"],
    ["BG", "петък, 10 юли 2026"],
  ])("uses regional day labels for %s", (region, label) => {
    render(
      <FormattingProvider locale={region} uiLocale="en">
        <Calendar mode="single" defaultMonth={new Date(2026, 6, 1)} />
      </FormattingProvider>,
    );

    expect(screen.getByRole("button", { name: label })).toBeInTheDocument();
  });

  it("formats month choices with the formatting locale", () => {
    render(
      <FormattingProvider locale="ja-JP" uiLocale="en">
        <MonthYearPicker value="2026-01" maxDate="2026-12" />
      </FormattingProvider>,
    );

    expect(screen.getByRole("button", { name: "1月" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Jan" })).not.toBeInTheDocument();
  });

  it.each(["fa-IR", "th-TH"])(
    "keeps Gregorian month picker state aligned with %s labels",
    async (locale) => {
      const user = userEvent.setup();
      const onChange = vi.fn();
      const january = new Intl.DateTimeFormat(locale, {
        calendar: "gregory",
        month: "long",
        timeZone: "UTC",
      }).format(new Date(Date.UTC(2020, 0, 1)));
      const year = new Intl.DateTimeFormat(locale, {
        calendar: "gregory",
        year: "numeric",
        timeZone: "UTC",
      }).format(new Date(Date.UTC(2026, 0, 1)));

      render(
        <FormattingProvider locale={locale} uiLocale="en">
          <MonthYearPicker value="2026-01" maxDate="2026-12" onChange={onChange} />
        </FormattingProvider>,
      );

      expect(screen.getByText(year)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: january }));
      expect(onChange).toHaveBeenCalledWith("2026-01");
    },
  );

  it.each(["fa-IR", "th-TH"])("labels the Gregorian report month correctly in %s", (locale) => {
    const expected = new Intl.DateTimeFormat(locale, {
      calendar: "gregory",
      month: "long",
      year: "numeric",
      timeZone: "UTC",
    }).format(new Date(Date.UTC(2026, 7, 1)));

    render(
      <FormattingProvider locale={locale} uiLocale="en">
        <MonthSwitcher
          selectedMonth="2026-08"
          availableMonths={["2026-08"]}
          onMonthChange={vi.fn()}
        />
      </FormattingProvider>,
    );

    expect(screen.getByText(expected)).toBeInTheDocument();
  });

  it("uses UI-language labels for DayPicker controls", () => {
    render(
      <FormattingProvider locale="de-DE" uiLocale="en">
        <Calendar defaultMonth={new Date(2026, 7, 1)} />
      </FormattingProvider>,
    );

    expect(screen.getByRole("button", { name: "Previous month" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Next month" })).toBeInTheDocument();
  });

  it("uses UI-language labels for React Aria calendar controls", async () => {
    const user = userEvent.setup();
    render(
      <FormattingProvider locale="de-DE" uiLocale="en">
        <DatePickerInput value="2026-08-18" onChange={vi.fn()} />
      </FormattingProvider>,
    );

    await user.click(screen.getByRole("button", { name: /Pick a date/ }));

    expect(await screen.findByRole("button", { name: "Previous month" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Next month" })).toBeInTheDocument();
  });
});

describe("period calendar in a non-Gregorian locale", () => {
  it("reports a picked year in the Gregorian calendar", async () => {
    const user = userEvent.setup();
    const onPickPeriod = vi.fn();
    render(
      <FormattingProvider locale="th-TH-u-ca-buddhist" uiLocale="en">
        <PeriodCalendar
          aria-label="Year"
          pickLevel="year"
          defaultFocusedValue={new CalendarDate(2025, 1, 1)}
          onPickPeriod={onPickPeriod}
        />
      </FormattingProvider>,
    );
    await user.click(screen.getByRole("button", { name: /2025/ }));
    const picked = onPickPeriod.mock.lastCall?.[0];
    expect(picked.calendar.identifier).toBe("gregory");
    expect(picked.year).toBe(2025);
  });
});
