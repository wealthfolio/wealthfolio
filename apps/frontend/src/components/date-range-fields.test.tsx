import { createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DateRangeFields, FormattingProvider, type DateRangeFieldsValue } from "@wealthfolio/ui";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

function Harness({
  initial,
  onChange,
}: {
  initial?: DateRangeFieldsValue;
  onChange: (next: DateRangeFieldsValue | undefined) => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <DateRangeFields
      value={value}
      onChange={(next) => {
        onChange(next);
        setValue(next);
      }}
    />
  );
}

function renderFields(initial?: DateRangeFieldsValue) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <FormattingProvider locale="en-GB" uiLocale="en">
      <Harness initial={initial} onChange={onChange} />
    </FormattingProvider>,
  );
  const field = (name: "Start" | "End") =>
    within(screen.getByRole("group", { name })).getAllByRole("spinbutton");
  return { user, onChange, field };
}

const day = (iso: string) => new Date(`${iso}T00:00:00`);

describe("DateRangeFields", () => {
  it("applies a typed date once, when its year is complete", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("Start")[0]);
    await user.keyboard("1503202");
    expect(onChange).not.toHaveBeenCalled();

    await user.keyboard("6");
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("applies nothing while a date is partly typed", async () => {
    const { user, onChange, field } = renderFields();

    await user.click(field("End")[0]);
    await user.keyboard("1503");

    expect(onChange).not.toHaveBeenCalled();
  });

  it("refuses a start after the end, and keeps showing what was typed", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-02-20"),
    });

    await user.click(field("Start")[1]);
    await user.keyboard("03");

    expect(onChange).not.toHaveBeenCalled();
    expect(field("Start")[1]).toHaveTextContent("03");
  });

  it("clears both dates", async () => {
    const { user, onChange } = renderFields({ from: day("2026-01-10"), to: day("2026-02-20") });

    await user.click(screen.getByRole("button", { name: "Clear" }));

    expect(onChange).toHaveBeenCalledWith(undefined);
    expect(screen.queryByRole("button", { name: "Clear" })).not.toBeInTheDocument();
  });

  it("picks the end from the calendar right away", async () => {
    const { user, onChange } = renderFields({ from: day("2026-01-10"), to: day("2026-01-20") });

    const end = screen.getByRole("group", { name: "End" });
    await user.click(within(end).getByRole("button", { name: /Pick a date/ }));
    const dialog = await screen.findByRole("dialog");
    // The start bounds the end's calendar.
    expect(within(dialog).getByRole("button", { name: /(^|\s)9 January 2026/ })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await user.click(within(dialog).getByRole("button", { name: /(^|\s)25 January 2026/ }));

    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-10"), to: day("2026-01-25") });
  });

  it("shows the current month on a click in an empty field, leaving the focus there for typing", async () => {
    const { user, onChange, field } = renderFields();
    const currentMonth = new Intl.DateTimeFormat("en-GB", {
      month: "long",
      year: "numeric",
    }).format(new Date());

    await user.click(field("Start")[0]);

    expect(
      await screen.findByRole("button", { name: new RegExp(`^${currentMonth}\\s*Choose month$`) }),
    ).toBeInTheDocument();
    expect(field("Start")[0]).toHaveFocus();

    await user.keyboard("15032026");
    expect(onChange).toHaveBeenCalledWith({ from: day("2026-03-15"), to: undefined });
  });

  it("opens on the month of the date already set", async () => {
    const { user, field } = renderFields({ from: day("2024-02-10"), to: undefined });

    await user.click(field("Start")[0]);

    expect(
      await screen.findByRole("button", { name: /^February 2024\s*Choose month$/ }),
    ).toBeInTheDocument();
  });

  it("closes the calendar shown from the field on Escape or a click elsewhere", async () => {
    const { user, field } = renderFields();

    await user.click(field("End")[0]);
    expect(await screen.findByRole("grid")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());

    await user.click(field("End")[0]);
    expect(await screen.findByRole("grid")).toBeInTheDocument();
    await user.click(document.body);
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
  });

  it("selects a day from the calendar shown from the field", async () => {
    const { user, onChange, field } = renderFields({ from: day("2026-01-10"), to: undefined });

    await user.click(field("Start")[0]);
    await user.click(await screen.findByRole("button", { name: /(^|\s)20 January 2026/ }));

    expect(onChange).toHaveBeenCalledWith({ from: day("2026-01-20"), to: undefined });
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
  });

  it("selects the whole date on a double-click, so digits retype it from the day", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-12-02"),
    });

    await user.dblClick(field("End")[2]);
    expect(screen.getByRole("group", { name: "End" })).toHaveAttribute("data-whole-selected");
    expect(field("End")[0]).toHaveFocus();

    await user.keyboard("15032026");
    expect(onChange).toHaveBeenLastCalledWith({ from: day("2026-01-10"), to: day("2026-03-15") });
    expect(screen.getByRole("group", { name: "End" })).not.toHaveAttribute("data-whole-selected");
  });

  it("clears the whole date on Backspace after Ctrl+A", async () => {
    const { user, onChange, field } = renderFields({
      from: day("2026-01-10"),
      to: day("2026-12-02"),
    });

    await user.click(field("Start")[1]);
    await user.keyboard("{Control>}a{/Control}");
    expect(screen.getByRole("group", { name: "Start" })).toHaveAttribute("data-whole-selected");

    await user.keyboard("{Backspace}");
    expect(onChange).toHaveBeenLastCalledWith({ from: undefined, to: day("2026-12-02") });
  });

  it("keeps a press in blank space beside a field from focusing it", () => {
    const { field } = renderFields({ from: day("2026-01-10"), to: undefined });
    const outside = document.body;
    const caretAt = (node: Node) =>
      vi
        .spyOn(document, "caretPositionFromPoint")
        .mockReturnValue({ offsetNode: node } as CaretPosition);
    // jsdom has no layout, so the browser's caret placement is stubbed.
    document.caretPositionFromPoint ??= () => null;

    caretAt(field("Start")[2].firstChild ?? field("Start")[2]);
    const besideField = createEvent.mouseDown(outside);
    fireEvent(outside, besideField);
    expect(besideField.defaultPrevented).toBe(true);

    caretAt(outside);
    const elsewhere = createEvent.mouseDown(outside);
    fireEvent(outside, elsewhere);
    expect(elsewhere.defaultPrevented).toBe(false);
  });
});
