import { afterEach, expect, it, vi } from "vitest";
import { incomeEndAge } from "./dashboard-math";
import { createExpenseItem, isOneTime } from "./expense-items";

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
