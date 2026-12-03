import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DateRangeFields, FormattingProvider, type DateRangeFieldsValue } from "@wealthfolio/ui";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

function Harness({
  initial,
  onChange,
  layout,
}: {
  initial?: DateRangeFieldsValue;
  onChange: (next: DateRangeFieldsValue | undefined) => void;
  layout?: "inline" | "stacked";
}) {
  const [value, setValue] = useState(initial);
  return (
    <DateRangeFields
      layout={layout}
      value={value}
      onChange={(next) => {
        onChange(next);
        setValue(next);
      }}
    />
  );
}

function renderFields(
  initial?: DateRangeFieldsValue,
  locale = "en-GB",
  layout?: "inline" | "stacked",
) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <FormattingProvider locale={locale} uiLocale="en">
      <Harness initial={initial} onChange={onChange} layout={layout} />
    </FormattingProvider>,
  );
  const field = (name: "Start" | "End") => screen.getByRole("textbox", { name });
  return { user, onChange, field };
}

const day = (iso: string) => new Date(`${iso}T00:00:00`);
const dayName = (date: string) => new RegExp(`(^|\\s)${date}`);

describe("DateRangeFields typing", () => {
  it("adds the separators as the digits come and applies the date once complete", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("Start"));
    await user.keyboard("15");
    expect(field("Start")).toHaveValue("15");
    await user.keyboard("0");
    expect(field("Start")).toHaveValue("15/0");
    await user.keyboard("3202");
    expect(field("Start")).toHaveValue("15/03/202");
    expect(onChange).not.toHaveBeenCalled();

    await user.keyboard("6");
    expect(field("Start")).toHaveValue("15/03/2026");
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("follows the locale's order", async () => {
    const { user, onChange, field } = renderFields(undefined, "en-US");

    expect(field("End")).toHaveAttribute("placeholder", "mm/dd/yyyy");
    await user.click(field("End"));
    await user.keyboard("03152026");

    expect(field("End")).toHaveValue("03/15/2026");
    expect(onChange).toHaveBeenCalledWith({ from: undefined, to: day("2026-03-15") });
  });

  it("pads a single-digit day or month followed by a separator", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("Start"));
    await user.keyboard("1/3/2026");

    expect(field("Start")).toHaveValue("01/03/2026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-01"), to: undefined });
  });

  it("marks a date that does not exist and applies nothing", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("Start"));
    await user.keyboard("31022026");

    expect(field("Start")).toHaveAttribute("aria-invalid", "true");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("refuses a start after the end, and keeps showing what was typed", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-02-20"),
    });

    await user.tripleClick(field("Start"));
    await user.keyboard("03032026");

    expect(onChange).not.toHaveBeenCalled();
    expect(field("Start")).toHaveValue("03/03/2026");
    expect(field("Start")).toHaveAttribute("aria-invalid", "true");
  });

  it("replaces the whole date once it is selected, and clears it when emptied", async () => {
    const { user, onChange, field } = renderFields({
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

  it("reads a pasted ISO date in the field's order", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("Start"));
    await user.paste("2026-03-15");

    expect(field("Start")).toHaveValue("15/03/2026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("clears both dates", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-02-20"),
    });

    await user.click(screen.getByRole("button", { name: "Clear" }));

    expect(onChange).toHaveBeenCalledWith(undefined);
    expect(field("Start")).toHaveValue("");
    expect(field("End")).toHaveValue("");
  });
});

describe("DateRangeFields review fixes", () => {
  it("pairs a typed date with the date typed in the other field, even one refused while out of order", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-03-01"),
      to: day("2026-03-31"),
    });

    await user.tripleClick(field("Start"));
    await user.keyboard("01042026");
    expect(onChange).not.toHaveBeenCalled();

    await user.tripleClick(field("End"));
    await user.keyboard("30042026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-04-01"), to: day("2026-04-30") });
    expect(field("Start")).toHaveValue("01/04/2026");
  });

  it("drops a first click in the calendar once a date is typed instead", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-01"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(await screen.findByRole("button", { name: dayName("5 January 2026") }));
    await user.tripleClick(field("Start"));
    await user.keyboard("10012026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-01-20") });

    await user.click(document.body);
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-01-20") });
  });

  it("rewrites the date in the new order when the locale changes", () => {
    const value = { from: day("2026-03-15"), to: undefined };
    const { rerender } = render(
      <FormattingProvider locale="en-GB" uiLocale="en">
        <DateRangeFields value={value} onChange={vi.fn()} />
      </FormattingProvider>,
    );
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("15/03/2026");

    rerender(
      <FormattingProvider locale="en-US" uiLocale="en">
        <DateRangeFields value={value} onChange={vi.fn()} />
      </FormattingProvider>,
    );
    expect(screen.getByRole("textbox", { name: "Start" })).toHaveValue("03/15/2026");
  });

  it("keeps the focus in the field while moving through the calendar's levels", async () => {
    const { user, field } = renderFields({ from: day("2026-01-10"), to: undefined });

    await user.click(field("Start"));
    await user.click(await screen.findByRole("button", { name: /^January 2026\s*Choose month$/ }));
    expect(field("Start")).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Next year" }));
    await user.click(screen.getByRole("button", { name: "March 2027" }));
    expect(field("Start")).toHaveFocus();
    expect(screen.getByRole("button", { name: /^March 2027\s*Choose month$/ })).toBeInTheDocument();
  });
});

describe("DateRangeFields calendar", () => {
  it("shows the current month on a click, leaving the focus in the field for typing", async () => {
    const { user, onChange, field } = renderFields();
    const monthTitle = new Intl.DateTimeFormat("en-GB", { month: "long", year: "numeric" }).format(
      new Date(),
    );

    await user.click(field("Start"));
    expect(
      await screen.findByRole("button", { name: new RegExp(`^${monthTitle}\\s*Choose month$`) }),
    ).toBeInTheDocument();
    expect(field("Start")).toHaveFocus();

    await user.keyboard("15032026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("opens on the month of the date already set, and follows a typed month", async () => {
    const { user, field } = renderFields({ from: day("2024-02-10"), to: undefined });

    await user.click(field("End"));
    expect(
      await screen.findByRole("button", { name: /^February 2024\s*Choose month$/ }),
    ).toBeInTheDocument();

    await user.keyboard("15062025");
    expect(
      await screen.findByRole("button", { name: /^June 2025\s*Choose month$/ }),
    ).toBeInTheDocument();
  });

  it("closes on Escape or a click elsewhere", async () => {
    const { user, field } = renderFields();

    await user.click(field("End"));
    expect(await screen.findByRole("grid")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());

    await user.click(field("End"));
    expect(await screen.findByRole("grid")).toBeInTheDocument();
    await user.click(document.body);
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
  });

  it("picks a range in two clicks, applying nothing before the second", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(await screen.findByRole("button", { name: dayName("12 January 2026") }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("grid")).toBeInTheDocument();
    expect(field("Start")).toHaveFocus();

    // The range under way shows up to the day under the pointer.
    await user.hover(screen.getByRole("button", { name: dayName("28 January 2026") }));
    expect(
      screen.getByRole("button", { name: dayName("20 January 2026") }).firstElementChild,
    ).toHaveClass("bg-accent");

    await user.click(screen.getByRole("button", { name: dayName("28 January 2026") }));
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-12"), to: day("2026-01-28") });
    expect(field("Start")).toHaveValue("12/01/2026");
    expect(field("End")).toHaveValue("28/01/2026");
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
  });

  it("picks a single day with two clicks on it", async () => {
    const { user, onChange, field } = renderFields({ from: day("2026-01-10"), to: undefined });

    await user.click(field("Start"));
    await user.dblClick(await screen.findByRole("button", { name: dayName("15 January 2026") }));

    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-15"), to: day("2026-01-15") });
  });

  it("sets only the end from the End field's calendar", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("End"));
    await user.click(await screen.findByRole("button", { name: dayName("25 January 2026") }));

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-10"), to: day("2026-01-25") });
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
  });

  it("starts a new range from the End field's calendar when the day falls before the start", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("End"));
    await user.click(await screen.findByRole("button", { name: dayName("5 January 2026") }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("grid")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: dayName("8 January 2026") }));
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-05"), to: day("2026-01-08") });
  });

  it("keeps a single clicked day as the start when the calendar closes", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-01-20"),
    });

    await user.click(field("Start"));
    await user.click(await screen.findByRole("button", { name: dayName("15 January 2026") }));
    await user.keyboard("{Escape}");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-15"), to: day("2026-01-20") });

    // A start after the end drops the end.
    await user.click(field("Start"));
    await user.click(await screen.findByRole("button", { name: dayName("25 January 2026") }));
    await user.click(document.body);
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-25"), to: undefined });
  });

  it("moves the focus into the calendar from its button or Arrow Down, for the keyboard", async () => {
    const { user, onChange, field } = renderFields({ from: day("2026-01-10"), to: undefined });

    await user.click(screen.getAllByRole("button", { name: "Pick a date" })[0]);
    await waitFor(() =>
      expect(document.activeElement).toHaveAccessibleName(dayName("10 January 2026")),
    );
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
    expect(field("Start")).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    await waitFor(() =>
      expect(document.activeElement).toHaveAccessibleName(dayName("10 January 2026")),
    );
    await user.keyboard("{ArrowRight}{Enter}{Enter}");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-11"), to: day("2026-01-11") });
  });

  it("only brings up the keyboard on a tap, the calendar coming from its button", async () => {
    const { user, onChange, field } = renderFields(undefined, "en-GB", "stacked");

    await user.pointer({ keys: "[TouchA]", target: field("Start") });
    expect(field("Start")).toHaveFocus();
    expect(screen.queryByRole("grid")).not.toBeInTheDocument();
    await user.keyboard("15032026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });

    await user.click(screen.getAllByRole("button", { name: "Pick a date" })[1]);
    expect(await screen.findByRole("grid")).toBeInTheDocument();
  });
});
