import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import {
  DateRangePanel,
  FormattingProvider,
  type DateRangePanelDraft,
  type DateRangePanelValue,
} from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";
import arUi from "@/i18n/locales/ar/ui.json";
import deUi from "@/i18n/locales/de/ui.json";

interface Options {
  locale?: string;
  uiLocale?: string;
  allowOpenEnded?: boolean;
  visibleMonths?: 1 | 2;
  independentEndpoints?: boolean;
}

function renderPanel(
  initial?: DateRangePanelValue,
  {
    locale = "en-GB",
    uiLocale = "en",
    allowOpenEnded = true,
    visibleMonths = 1,
    independentEndpoints = false,
  }: Options = {},
) {
  const user = userEvent.setup();
  const onChange = vi.fn<(draft: DateRangePanelDraft) => void>();
  render(
    <FormattingProvider locale={locale} uiLocale={uiLocale}>
      <DateRangePanel
        defaultValue={initial}
        allowOpenEnded={allowOpenEnded}
        visibleMonths={visibleMonths}
        independentEndpoints={independentEndpoints}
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

  it.each([
    ["sv-SE", "yyyy-mm-dd"],
    ["en-US", "mm/dd/yyyy"],
    ["de-DE", "dd.mm.yyyy"],
    ["ar-EG", "dd/mm/yyyy"],
  ])("uses a format placeholder for %s", (locale, placeholder) => {
    const { field } = renderPanel(undefined, { locale, uiLocale: "en" });
    expect(field("Start")).toHaveAttribute("placeholder", placeholder);
    expect(field("End")).toHaveAttribute("placeholder", placeholder);
  });

  it.each([
    ["de", "de-DE", "tt.mm.jjjj"],
    ["ar", "sv-SE", "\u2067سنة\u2069-\u2067شهر\u2069-\u2067يوم\u2069"],
  ])("localizes the %s placeholder in %s date order", async (uiLocale, locale, placeholder) => {
    const i18n = createInstance();
    await i18n.init({
      lng: uiLocale,
      fallbackLng: false,
      resources: { ar: { ui: arUi }, de: { ui: deUi } },
    });
    render(
      <I18nextProvider i18n={i18n}>
        <FormattingProvider locale={locale} uiLocale={uiLocale}>
          <DateRangePanel
            defaultValue={undefined}
            onChange={vi.fn()}
            labels={{ start: "Start", end: "End" }}
          />
        </FormattingProvider>
      </I18nextProvider>,
    );

    expect(screen.getByRole("textbox", { name: "Start" })).toHaveAttribute(
      "placeholder",
      placeholder,
    );
    expect(screen.getByRole("textbox", { name: "End" })).toHaveAttribute(
      "placeholder",
      placeholder,
    );
  });

  it.each([
    ["en-GB", "15/03/2026"],
    ["ar-EG", "١٥/٠٣/٢٠٢٦"],
  ])("accepts Arabic digits with the %s formatting region", async (locale, displayedDate) => {
    const { user, field, draft } = renderPanel(undefined, { locale, uiLocale: "ar" });

    await user.click(field("Start"));
    await user.paste("١٥\u200f/٠٣\u200f/٢٠٢٦");
    expect(field("Start")).toHaveValue(displayedDate);
    expect(draft()?.range?.from).toEqual(day("2026-03-15"));

    await user.click(field("End"));
    await user.keyboard("١٥٠٣٢٠٢٦");
    expect(field("End")).toHaveValue(displayedDate);
    expect(draft()).toEqual({
      range: { from: day("2026-03-15"), to: day("2026-03-15") },
      canApply: true,
    });
  });

  it("accepts a pasted date with its regional trailing punctuation", async () => {
    const { user, field, draft } = renderPanel(undefined, { locale: "ko-KR" });
    await user.click(field("Start"));
    await user.paste("2026. 3. 15.");
    expect(draft()).toEqual({ range: { from: day("2026-03-15"), to: undefined }, canApply: true });
  });

  it("formats composed text only when the input method commits it", () => {
    const { field, draft } = renderPanel(undefined, { locale: "ja-JP" });
    const input = field("Start");
    fireEvent.compositionStart(input);
    fireEvent.change(input, { target: { value: "２０２６０３１５" } });
    expect(input).toHaveValue("２０２６０３１５");
    expect(draft()?.canApply).toBe(false);

    fireEvent.compositionEnd(input);
    expect(input).toHaveValue("2026/03/15");
    expect(draft()).toEqual({ range: { from: day("2026-03-15"), to: undefined }, canApply: true });
  });

  it("preserves an invalid paste and distinguishes a partial date from a blank field", async () => {
    const { user, field, draft } = renderPanel({ from: undefined, to: day("2026-04-20") });

    await user.click(field("Start"));
    await user.paste("bad date");
    expect(field("Start")).toHaveValue("bad date");
    expect(field("Start")).toHaveAccessibleDescription(/Enter a valid date/);
    expect(draft()?.canApply).toBe(false);

    await user.clear(field("Start"));
    await user.keyboard("1503");
    await user.tab();
    expect(field("Start")).toHaveValue("15/03");
    expect(field("Start")).toHaveAccessibleDescription(/Enter a valid date/);
    expect(draft()?.canApply).toBe(false);

    await user.clear(field("Start"));
    expect(field("Start")).not.toHaveAttribute("aria-invalid");
    expect(draft()).toEqual({ range: { from: undefined, to: day("2026-04-20") }, canApply: true });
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

  it("keeps invalid Start text when selecting End in the calendar", async () => {
    const { user, field, draft } = renderPanel(
      { from: day("2026-01-10"), to: day("2026-01-20") },
      { independentEndpoints: true },
    );
    await user.tripleClick(field("Start"));
    await user.keyboard("invalid");
    await user.click(field("End"));
    await user.click(dayButton("25 January 2026"));
    expect(field("Start")).toHaveValue("invalid");
    expect(field("End")).toHaveValue("25/01/2026");
    expect(draft()?.canApply).toBe(false);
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

  it("can open either visible month's year or month directly", async () => {
    const { user, field, draft } = renderPanel(
      { from: day("2026-12-10"), to: day("2027-01-20") },
      { independentEndpoints: true, visibleMonths: 2 },
    );
    await user.click(field("Start"));
    await user.click(screen.getByRole("button", { name: "January 2027 Choose year" }));
    expect(screen.getByRole("button", { name: /^2027$/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /^2024$/ }));
    await user.click(screen.getByRole("button", { name: "June 2024" }));
    expect(field("Start")).toHaveFocus();
    expect(draft()).toBeUndefined();
    await user.click(dayButton("15 June 2024"));
    expect(draft()?.range).toEqual({ from: day("2024-06-15"), to: day("2027-01-20") });

    await user.click(screen.getByRole("button", { name: "June 2024 Choose month" }));
    expect(screen.getByRole("button", { name: "February 2024" })).toBeInTheDocument();
  });

  it("moves keyboard focus into the year grid when opening it from the header", async () => {
    const { user } = renderPanel({ from: day("2026-01-10") }, { independentEndpoints: true });
    const yearJump = screen.getByRole("button", { name: "January 2026 Choose year" });
    yearJump.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: /^2026$/ })).toHaveFocus();
    await user.keyboard("{ArrowRight}{Enter}");
    expect(screen.getByRole("button", { name: "January 2027" })).toHaveFocus();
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
