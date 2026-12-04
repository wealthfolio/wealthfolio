import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DateRangePanel, FormattingProvider, type DateRangePanelValue } from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";

interface Options {
  locale?: string;
  uiLocale?: string;
  allowOpenEnded?: boolean;
  visibleMonths?: 1 | 2;
}

function renderPanel(
  initial?: DateRangePanelValue,
  { locale = "en-GB", uiLocale = "en", allowOpenEnded = true, visibleMonths = 1 }: Options = {},
) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <FormattingProvider locale={locale} uiLocale={uiLocale}>
      <DateRangePanel
        defaultValue={initial}
        allowOpenEnded={allowOpenEnded}
        visibleMonths={visibleMonths}
        onChange={onChange}
      />
    </FormattingProvider>,
  );
  const field = (name: "Start" | "End") => screen.getByRole("textbox", { name });
  const draft = () => onChange.mock.lastCall?.[0];
  return { user, onChange, field, draft };
}

const monthYear = () => new Date().toLocaleDateString("en-GB", { month: "long", year: "numeric" });
const day = (iso: string) => new Date(`${iso}T00:00:00`);
const dayButton = (date: string) =>
  screen.getByRole("button", { name: new RegExp(`(^|\\s)${date}`) });

describe("DateRangePanel typing", () => {
  it("adds the separators as the digits come, and drafts the date once complete", async () => {
    const { user, field, draft } = renderPanel();

    await user.click(field("Start"));
    await user.keyboard("15");
    expect(field("Start")).toHaveValue("15");
    expect(draft()).toEqual({ range: undefined, canApply: false });
    await user.keyboard("0");
    expect(field("Start")).toHaveValue("15/0");
    await user.keyboard("32026");
    expect(field("Start")).toHaveValue("15/03/2026");
    expect(draft()).toEqual({ range: { from: day("2026-03-15"), to: undefined }, canApply: true });
  });

  it("follows the formatting region, not the interface language", async () => {
    const { user, field, draft } = renderPanel(undefined, { locale: "en-US", uiLocale: "fr" });

    await user.click(field("Start"));
    await user.keyboard("03152026");
    expect(field("Start")).toHaveValue("03/15/2026");
    expect(draft()?.range).toEqual({ from: day("2026-03-15"), to: undefined });
  });

  it("pads a single-digit day or month followed by a separator, and reads a pasted ISO date", async () => {
    const { user, field, draft } = renderPanel();

    await user.click(field("Start"));
    await user.keyboard("1/3/2026");
    expect(field("Start")).toHaveValue("01/03/2026");

    await user.click(field("End"));
    await user.paste("2026-03-15");
    expect(field("End")).toHaveValue("15/03/2026");
    expect(draft()).toEqual({
      range: { from: day("2026-03-01"), to: day("2026-03-15") },
      canApply: true,
    });
  });

  it("cannot apply a date that does not exist, a half-typed date, or a start after the end", async () => {
    const { user, field, draft } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-02-20"),
    });

    await user.tripleClick(field("End"));
    await user.keyboard("31022026");
    expect(field("End")).toHaveAttribute("aria-invalid", "true");
    expect(draft()?.canApply).toBe(false);

    await user.tripleClick(field("End"));
    await user.keyboard("2802");
    expect(draft()?.canApply).toBe(false);
    await user.keyboard("2026");
    expect(draft()?.canApply).toBe(true);

    await user.tripleClick(field("Start"));
    await user.keyboard("03032026");
    expect(field("Start")).toHaveAttribute("aria-invalid", "true");
    expect(field("End")).toHaveAttribute("aria-invalid", "true");
    expect(draft()?.canApply).toBe(false);
  });

  it("empties a cleared field", async () => {
    const { user, field, draft } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-12-02"),
    });

    await user.tripleClick(field("End"));
    await user.keyboard("{Backspace}");
    expect(field("End")).toHaveValue("");
    expect(draft()).toEqual({ range: { from: day("2026-01-10"), to: undefined }, canApply: true });
  });

  it("needs both dates when open ends are not allowed", async () => {
    const { user, field, draft } = renderPanel(undefined, { allowOpenEnded: false });

    await user.click(field("Start"));
    await user.keyboard("10062025");
    expect(draft()?.canApply).toBe(false);
    await user.click(field("End"));
    await user.keyboard("10062025");
    expect(draft()).toEqual({
      range: { from: day("2025-06-10"), to: day("2025-06-10") },
      canApply: true,
    });
  });

  it("keeps a date being typed when the formatting region changes", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const panel = (locale: string) => (
      <FormattingProvider locale={locale} uiLocale="en">
        <DateRangePanel
          defaultValue={{ from: day("2026-03-15"), to: undefined }}
          allowOpenEnded
          onChange={onChange}
        />
      </FormattingProvider>
    );
    const { rerender } = render(panel("en-GB"));
    await user.tripleClick(screen.getByRole("textbox", { name: "Start" }));
    await user.keyboard("1");
    expect(onChange.mock.lastCall?.[0].canApply).toBe(false);
    rerender(panel("en-US"));
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("1");
  });

  it("rewrites the dates in the new order when the formatting region changes", () => {
    const value = { from: day("2026-03-15"), to: undefined };
    const { rerender } = render(
      <FormattingProvider locale="en-GB" uiLocale="en">
        <DateRangePanel defaultValue={value} onChange={vi.fn()} />
      </FormattingProvider>,
    );
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("15/03/2026");
    rerender(
      <FormattingProvider locale="en-US" uiLocale="en">
        <DateRangePanel defaultValue={value} onChange={vi.fn()} />
      </FormattingProvider>,
    );
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("03/15/2026");
  });
});

describe("DateRangePanel calendar", () => {
  it("opens on the month of the range, and follows a typed month", async () => {
    const { user, field } = renderPanel({ from: day("2024-02-10"), to: undefined });

    expect(
      screen.getByRole("button", { name: /^February 2024\s*Choose month$/ }),
    ).toBeInTheDocument();
    await user.click(field("End"));
    await user.keyboard("15062025");
    expect(
      await screen.findByRole("button", { name: /^June 2025\s*Choose month$/ }),
    ).toBeInTheDocument();
  });

  it("picks a range in two clicks, previewing it, and keeps the focus in the field", async () => {
    const { user, field, draft } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(dayButton("12 January 2026"));
    expect(draft()).toEqual({ range: { from: day("2026-01-12"), to: undefined }, canApply: true });
    expect(field("Start")).toHaveFocus();
    expect(field("End")).toHaveValue("");

    await user.hover(dayButton("28 January 2026"));
    expect(dayButton("20 January 2026").firstElementChild).toHaveClass("bg-accent");

    await user.click(dayButton("28 January 2026"));
    expect(draft()).toEqual({
      range: { from: day("2026-01-12"), to: day("2026-01-28") },
      canApply: true,
    });
    expect(field("Start")).toHaveValue("12/01/2026");
    expect(field("End")).toHaveValue("28/01/2026");
  });

  it("picks a single day with two clicks on it", async () => {
    const { user, draft } = renderPanel({ from: day("2026-01-10"), to: undefined });

    await user.dblClick(dayButton("15 January 2026"));
    expect(draft()?.range).toEqual({ from: day("2026-01-15"), to: day("2026-01-15") });
  });

  it("needs the second click when open ends are not allowed", async () => {
    const { user, draft } = renderPanel(
      { from: day("2026-01-10"), to: day("2026-01-20") },
      { allowOpenEnded: false },
    );

    await user.click(dayButton("15 January 2026"));
    expect(draft()?.canApply).toBe(false);
    await user.click(dayButton("18 January 2026"));
    expect(draft()?.canApply).toBe(true);
  });

  it("sets only the end once the End field is used, unless the day falls before the start", async () => {
    const { user, field, draft } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("End"));
    await user.click(dayButton("25 January 2026"));
    expect(draft()?.range).toEqual({ from: day("2026-01-10"), to: day("2026-01-25") });

    await user.click(dayButton("5 January 2026"));
    expect(draft()?.range).toEqual({ from: day("2026-01-05"), to: undefined });
    await user.click(dayButton("8 January 2026"));
    expect(draft()?.range).toEqual({ from: day("2026-01-05"), to: day("2026-01-08") });
  });

  it("rewrites a half-typed field from a calendar click, even on the same date", async () => {
    const { user, field, draft } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.tripleClick(field("Start"));
    await user.keyboard("1");
    expect(draft()?.canApply).toBe(false);
    await user.click(dayButton("10 January 2026"));
    await user.click(dayButton("25 January 2026"));
    expect(field("Start")).toHaveValue("10/01/2026");
    expect(draft()).toEqual({
      range: { from: day("2026-01-10"), to: day("2026-01-25") },
      canApply: true,
    });
  });

  it("sets only the end from the End field when there is no start", async () => {
    const { user, field, draft } = renderPanel({ from: undefined, to: undefined });

    await user.click(field("End"));
    await user.click(dayButton(`20 ${monthYear()}`));
    expect(draft()?.range).toEqual({ from: undefined, to: expect.any(Date) });
    expect(field("Start")).toHaveValue("");
  });

  it("shows two months side by side, each title opening its own months", async () => {
    const { user } = renderPanel({ from: day("2026-01-10"), to: undefined }, { visibleMonths: 2 });

    expect(screen.getAllByRole("grid")).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: /(^|\s)1 February 2026/ })).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: /^February 2026\s*Choose month$/ }));
    expect(screen.getByRole("button", { name: "February 2026" })).toHaveAttribute("tabindex", "0");
  });

  it("opens the months of the first title's year while the focus is in the second month", async () => {
    const { user, field } = renderPanel(
      { from: day("2025-12-10"), to: undefined },
      { visibleMonths: 2 },
    );

    await user.click(field("End"));
    await user.keyboard("15012026");
    expect(
      screen.getByRole("button", { name: /^December 2025\s*Choose month$/ }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /^December 2025\s*Choose month$/ }));
    expect(screen.getByRole("group", { name: "2025" })).toBeInTheDocument();
  });

  it("keeps the focus in the field while moving through the calendar's levels", async () => {
    const { user, field } = renderPanel({ from: day("2026-01-10"), to: undefined });

    await user.click(field("Start"));
    await user.click(screen.getByRole("button", { name: /^January 2026\s*Choose month$/ }));
    expect(field("Start")).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Next year" }));
    await user.click(screen.getByRole("button", { name: "March 2027" }));
    expect(field("Start")).toHaveFocus();
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: /^March 2027\s*Choose month$/ }),
      ).toBeInTheDocument(),
    );
  });
});
