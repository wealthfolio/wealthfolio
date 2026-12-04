import { describe, expect, it } from "vitest";
import { validateDraft } from "./draft-utils";

describe("validateDraft — activity dates", () => {
  const dateErrors = (activityDate: unknown) =>
    validateDraft({ activityDate: activityDate as string }).errors.activityDate;

  it("flags a date no format could read", () => {
    // The interpreter returns a date cell no format reads as written.
    expect(dateErrors("09/16/2026 10:30")).toEqual(["Date not recognized"]);
  });

  it("accepts parsed, calendar and grid-edited dates", () => {
    expect(dateErrors("2026-09-16T04:00:00.000Z")).toBeUndefined();
    expect(dateErrors("2026-09-16")).toBeUndefined();
    expect(dateErrors(new Date(2026, 8, 16, 10, 30))).toBeUndefined();
  });

  it("still reports a missing date as required", () => {
    expect(dateErrors("")).toEqual(["Date is required"]);
  });
});
