import type { Holding } from "@/lib/types";
import { describe, expect, it } from "vitest";

import { holdingsForSession } from "./fork-performance";

describe("holdingsForSession", () => {
  it("keeps missing conversions unavailable and leaves cached moves intact", () => {
    const holdings = [
      { asOfDate: "2026-12-11", dayChange: { local: -20, base: null }, dayChangePct: null },
      { asOfDate: "2026-12-11", dayChange: { local: 10, base: 10 }, dayChangePct: 0.01 },
    ] as Holding[];

    const session = holdingsForSession(holdings, "2026-12-14");
    expect(session[0].dayChange).toEqual({ local: 0, base: null });
    expect(session[0].dayChangePct).toBeNull();
    expect(session[1].dayChangePct).toBe(0);
    expect(holdingsForSession(holdings)).toBe(holdings);
    expect(holdings[1].dayChange?.base).toBe(10);
    expect(holdings[1].dayChangePct).toBe(0.01);
  });
});
