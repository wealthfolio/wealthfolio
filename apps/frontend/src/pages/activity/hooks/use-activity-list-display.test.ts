import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";
import { spansAccounts } from "./use-activity-list-display";

const inAccounts = (...ids: string[]) => ids.map((accountId) => ({ accountId }) as ActivityDetails);

describe("spansAccounts", () => {
  it.each([
    [[], false],
    [["a"], false],
    [["a", "a"], false],
    [["a", "a", "b"], true],
  ])("tells whether %j covers several accounts: %s", (ids, expected) => {
    expect(spansAccounts(inAccounts(...ids))).toBe(expected);
  });
});
