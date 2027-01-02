import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DatePickerInput, FormattingProvider } from "@wealthfolio/ui";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

function Field({
  initial,
  enableTime,
  onChange,
  onBlur,
}: {
  initial?: Date;
  enableTime?: boolean;
  onChange?: (date: Date | undefined) => void;
  onBlur?: () => void;
}) {
  const [value, setValue] = useState<Date | undefined>(initial);
  return (
    <FormattingProvider locale="en-AU" uiLocale="en">
      <DatePickerInput
        value={value}
        enableTime={enableTime}
        onBlur={onBlur}
        onChange={(date) => {
          setValue(date);
          onChange?.(date);
        }}
      />
      <button type="button">Save</button>
    </FormattingProvider>
  );
}

async function typeInto(segment: RegExp, text: string) {
  const user = userEvent.setup();
  act(() => screen.getByRole("spinbutton", { name: segment }).focus());
  await user.keyboard(text);
  return user;
}

const typeYear = (text: string) => typeInto(/year/i, text);

describe("DatePickerInput year", () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 11, 23) });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it.each([
    ["26", 2026],
    ["75", 2075],
    ["76", 1976],
    ["98", 1998],
    ["00", 2000],
  ])("reads %s as %i when the field loses focus", async (typed, year) => {
    const onChange = vi.fn<(date: Date | undefined) => void>();
    const onBlur = vi.fn();
    render(<Field initial={new Date(2025, 10, 19)} onChange={onChange} onBlur={onBlur} />);

    const user = await typeYear(typed);
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(onChange.mock.lastCall?.[0]).toEqual(new Date(year, 10, 19));
    expect(screen.getByRole("spinbutton", { name: /year/i })).toHaveTextContent(String(year));
    expect(onBlur).toHaveBeenCalledOnce();
  });

  it.each([
    ["the year first", ["year", "26"], ["month", "02"]],
    ["the year last", ["month", "02"], ["year", "26"]],
  ])("moves an impossible day to a real one, with %s", async (_, first, second) => {
    const onChange = vi.fn<(date: Date | undefined) => void>();
    render(<Field initial={new Date(2025, 0, 31)} onChange={onChange} />);

    await typeInto(new RegExp(first[0], "i"), first[1]);
    const user = await typeInto(new RegExp(second[0], "i"), second[1]);
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(onChange.mock.lastCall?.[0]).toEqual(new Date(2026, 1, 28));
  });

  it("doesn't make up a year when it was cleared", async () => {
    const onChange = vi.fn<(date: Date | undefined) => void>();
    render(<Field initial={new Date(2025, 10, 19)} onChange={onChange} />);

    const user = await typeYear("{Backspace}{Backspace}{Backspace}{Backspace}");
    const calls = onChange.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(onChange).toHaveBeenCalledTimes(calls);
  });

  it("keeps the time", async () => {
    const onChange = vi.fn<(date: Date | undefined) => void>();
    render(<Field initial={new Date(2025, 10, 19, 14, 35)} enableTime onChange={onChange} />);

    const user = await typeYear("26");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(onChange.mock.lastCall?.[0]).toEqual(new Date(2026, 10, 19, 14, 35));
  });

  it("leaves a four-digit year alone", async () => {
    const onChange = vi.fn<(date: Date | undefined) => void>();
    render(<Field initial={new Date(2025, 10, 19)} onChange={onChange} />);

    const user = await typeYear("2024");
    const calls = onChange.mock.calls.length;
    expect(onChange.mock.lastCall?.[0]).toEqual(new Date(2024, 10, 19));

    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(onChange).toHaveBeenCalledTimes(calls);
  });
});
