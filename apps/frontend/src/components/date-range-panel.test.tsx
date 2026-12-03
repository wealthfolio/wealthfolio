import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DateRangePanel, FormattingProvider, type DateRangePanelValue } from "@wealthfolio/ui";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

interface Options {
  locale?: string;
  allowOpenEnded?: boolean;
}

function Harness({
  initial,
  onChange,
  onPicked,
  allowOpenEnded,
}: {
  initial?: DateRangePanelValue;
  onChange: (next: DateRangePanelValue | undefined) => void;
  onPicked: () => void;
  allowOpenEnded: boolean;
}) {
  const [value, setValue] = useState(initial);
  const [open, setOpen] = useState(true);
  return (
    <>
      <button type="button" onClick={() => setOpen((current) => !current)}>
        Toggle
      </button>
      {open && (
        <DateRangePanel
          value={value}
          allowOpenEnded={allowOpenEnded}
          onPicked={onPicked}
          onChange={(next) => {
            onChange(next);
            setValue(next);
          }}
        />
      )}
    </>
  );
}

function renderPanel(
  initial?: DateRangePanelValue,
  { locale = "en-GB", allowOpenEnded = true }: Options = {},
) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  const onPicked = vi.fn();
  render(
    <FormattingProvider locale={locale} uiLocale="en">
      <Harness
        initial={initial}
        onChange={onChange}
        onPicked={onPicked}
        allowOpenEnded={allowOpenEnded}
      />
    </FormattingProvider>,
  );
  const field = (name: "Start" | "End") => screen.getByRole("textbox", { name });
  const close = () => user.click(screen.getByRole("button", { name: "Toggle" }));
  return { user, onChange, onPicked, field, close };
}

const day = (iso: string) => new Date(`${iso}T00:00:00`);
const dayButton = (date: string) =>
  screen.getByRole("button", { name: new RegExp(`(^|\\s)${date}`) });

describe("DateRangePanel typing", () => {
  it("adds the separators as the digits come and applies the date once complete", async () => {
    const { user, onChange, field } = renderPanel();

    await user.click(field("Start"));
    await user.keyboard("15");
    expect(field("Start")).toHaveValue("15");
    await user.keyboard("0");
    expect(field("Start")).toHaveValue("15/0");
    await user.keyboard("3202");
    expect(onChange).not.toHaveBeenCalled();
    await user.keyboard("6");
    expect(field("Start")).toHaveValue("15/03/2026");
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("follows the locale's order", async () => {
    const { user, onChange, field } = renderPanel(undefined, { locale: "en-US" });

    expect(field("End")).toHaveAttribute("placeholder", "mm/dd/yyyy");
    await user.click(field("End"));
    await user.keyboard("03152026");
    expect(field("End")).toHaveValue("03/15/2026");
    expect(onChange).toHaveBeenCalledWith({ from: undefined, to: day("2026-03-15") });
  });

  it("pads a single-digit day or month followed by a separator, and reads a pasted ISO date", async () => {
    const { user, onChange, field } = renderPanel();

    await user.click(field("Start"));
    await user.keyboard("1/3/2026");
    expect(field("Start")).toHaveValue("01/03/2026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-03-01"), to: undefined });

    await user.click(field("End"));
    await user.paste("2026-03-15");
    expect(field("End")).toHaveValue("15/03/2026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-03-01"), to: day("2026-03-15") });
  });

  it("marks a date that does not exist, or a start after the end, and applies neither", async () => {
    const { user, onChange, field } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-02-20"),
    });

    await user.tripleClick(field("End"));
    await user.keyboard("31022026");
    expect(field("End")).toHaveAttribute("aria-invalid", "true");

    await user.tripleClick(field("Start"));
    await user.keyboard("03032026");
    expect(field("Start")).toHaveValue("03/03/2026");
    expect(field("Start")).toHaveAttribute("aria-invalid", "true");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("replaces the whole date once selected, and clears it when emptied", async () => {
    const { user, onChange, field } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-12-02"),
    });

    await user.tripleClick(field("End"));
    await user.keyboard("15032026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-03-15") });

    await user.tripleClick(field("End"));
    await user.keyboard("{Backspace}");
    expect(field("End")).toHaveValue("");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: undefined });
  });

  it("pairs a typed date with the date typed in the other field, even one refused while out of order", async () => {
    const { user, onChange, field } = renderPanel({
      from: day("2026-03-01"),
      to: day("2026-03-31"),
    });

    await user.tripleClick(field("Start"));
    await user.keyboard("01042026");
    expect(onChange).not.toHaveBeenCalled();
    await user.tripleClick(field("End"));
    await user.keyboard("30042026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-04-01"), to: day("2026-04-30") });
  });

  it("needs both dates when open ends are not allowed", async () => {
    const { user, onChange, field } = renderPanel(undefined, { allowOpenEnded: false });

    await user.click(field("Start"));
    await user.keyboard("10062025");
    expect(onChange).not.toHaveBeenCalled();
    await user.click(field("End"));
    await user.keyboard("10062025");
    expect(onChange).toHaveBeenCalledWith({ from: day("2025-06-10"), to: day("2025-06-10") });
  });

  it("rewrites the dates in the new order when the locale changes", () => {
    const value = { from: day("2026-03-15"), to: undefined };
    const { rerender } = render(
      <FormattingProvider locale="en-GB" uiLocale="en">
        <DateRangePanel value={value} onChange={vi.fn()} />
      </FormattingProvider>,
    );
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("15/03/2026");
    rerender(
      <FormattingProvider locale="en-US" uiLocale="en">
        <DateRangePanel value={value} onChange={vi.fn()} />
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

  it("picks a range in two clicks, previewing it, and applies nothing before the second", async () => {
    const { user, onChange, onPicked, field } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(dayButton("12 January 2026"));
    expect(onChange).not.toHaveBeenCalled();
    expect(field("Start")).toHaveFocus();

    await user.hover(dayButton("28 January 2026"));
    expect(dayButton("20 January 2026").firstElementChild).toHaveClass("bg-accent");

    await user.click(dayButton("28 January 2026"));
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-12"), to: day("2026-01-28") });
    expect(onPicked).toHaveBeenCalledTimes(1);
    expect(field("Start")).toHaveValue("12/01/2026");
    expect(field("End")).toHaveValue("28/01/2026");
  });

  it("picks a single day with two clicks on it", async () => {
    const { user, onChange } = renderPanel({ from: day("2026-01-10"), to: undefined });

    await user.dblClick(dayButton("15 January 2026"));
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-15"), to: day("2026-01-15") });
  });

  it("sets only the end once the End field is used, unless the day falls before the start", async () => {
    const { user, onChange, field } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("End"));
    await user.click(dayButton("25 January 2026"));
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-01-25") });

    await user.click(field("End"));
    await user.click(dayButton("5 January 2026"));
    expect(onChange).toHaveBeenCalledTimes(1);
    await user.click(dayButton("8 January 2026"));
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-05"), to: day("2026-01-08") });
  });

  it("keeps a single clicked day as the start when the panel closes, if open ends are allowed", async () => {
    const { user, onChange, close } = renderPanel({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(dayButton("15 January 2026"));
    await close();
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-15"), to: day("2026-01-20") });
  });

  it("drops a single clicked day when the panel closes, if both dates are needed", async () => {
    const { user, onChange, close } = renderPanel(
      { from: day("2026-01-10"), to: day("2026-01-20") },
      { allowOpenEnded: false },
    );

    await user.click(dayButton("15 January 2026"));
    await close();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("drops a first click in the calendar once a date is typed instead", async () => {
    const { user, onChange, field, close } = renderPanel({
      from: day("2026-01-01"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(dayButton("5 January 2026"));
    await user.tripleClick(field("Start"));
    await user.keyboard("10012026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-01-20") });
    await close();
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-01-20") });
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
