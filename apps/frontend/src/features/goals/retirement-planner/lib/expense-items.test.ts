import { afterEach, expect, it, vi } from "vitest";
import { incomeEndAge } from "./dashboard-math";
import { countsWhileSaving, createExpenseItem, isOneTime } from "./expense-items";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each([undefined, {}])("creates distinct expense IDs without crypto APIs (%j)", (crypto) => {
  vi.stubGlobal("crypto", crypto);
  vi.spyOn(Date, "now").mockReturnValue(1234);
  const first = createExpenseItem("Housing", 1000);
  const second = createExpenseItem("Travel", 200);
  expect(first.id).toBeTruthy();
  expect(second.id).not.toBe(first.id);
  expect(createExpenseItem("Existing", 10, { id: "saved-expense" }).id).toBe("saved-expense");
});

it("counts a one-time amount while saving only when it is marked and still ahead", () => {
  const bill = { startAge: 50, endAge: 51 };
  expect(countsWhileSaving({ ...bill, appliesWhileSaving: true }, 45)).toBe(true);
  expect(countsWhileSaving({ ...bill, appliesWhileSaving: true }, 50)).toBe(true);
  // Saved before the marker existed, or switched off.
  expect(countsWhileSaving(bill, 45)).toBe(false);
  expect(countsWhileSaving({ ...bill, appliesWhileSaving: false }, 45)).toBe(false);
  // Its year has passed: the plan starts after it.
  expect(countsWhileSaving({ ...bill, appliesWhileSaving: true }, 51)).toBe(false);
  // A marker left on an amount that repeats means nothing.
  expect(countsWhileSaving({ startAge: 50, endAge: 52, appliesWhileSaving: true }, 45)).toBe(false);
});

it("counts only a one-year item as one time, like is_single_year in core", () => {
  expect(isOneTime({ startAge: 65, endAge: 66 })).toBe(true);
  expect(isOneTime({ startAge: 65, endAge: 67 })).toBe(false);
  expect(isOneTime({ endAge: 66 })).toBe(false);
  expect(isOneTime({ startAge: 65 })).toBe(false);

  // A fund stops by its own rules, whatever end age it carries.
  const fund = {
    id: "fund",
    label: "Fund",
    streamType: "dc" as const,
    startAge: 65,
    endAge: 66,
    adjustForInflation: false,
  };
  expect(isOneTime({ startAge: fund.startAge, endAge: incomeEndAge(fund) })).toBe(false);
});
