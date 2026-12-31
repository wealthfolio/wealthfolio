import { describe, expect, it } from "vitest";
import { isDeletionRemembered } from "./broker-deletion";

describe("isDeletionRemembered", () => {
  it.each([
    ["a record id", { sourceSystem: "SNAPTRADE", sourceRecordId: "txn-1" }],
    ["an idempotency key", { sourceSystem: "snaptrade", idempotencyKey: "abc" }],
    ["an import run in place of a source", { importRunId: "run-1", idempotencyKey: "abc" }],
  ])("is true for a broker row with %s", (_label, activity) => {
    expect(isDeletionRemembered(activity)).toBe(true);
  });

  it.each([
    ["has nothing a sync can match", { sourceSystem: "SNAPTRADE" }],
    ["has only blank keys", { sourceSystem: "SNAPTRADE", sourceRecordId: " ", idempotencyKey: "" }],
    ["has only a manual key", { sourceSystem: "SNAPTRADE", idempotencyKey: "manual:abc" }],
    ["was entered by hand", { sourceSystem: "MANUAL", sourceRecordId: "txn-1" }],
    ["came from a CSV file", { sourceSystem: " csv ", idempotencyKey: "abc" }],
    ["names neither a source nor an import run", { idempotencyKey: "abc" }],
    ["has an import run and no key", { importRunId: "run-1" }],
  ])("is false for a row that %s", (_label, activity) => {
    expect(isDeletionRemembered(activity)).toBe(false);
  });

  it("is false without a row", () => {
    expect(isDeletionRemembered(null)).toBe(false);
  });
});
