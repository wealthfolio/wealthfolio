import { describe, expect, it } from "vitest";
import enSync from "@/i18n/locales/en/sync.json";

const BANNED_INTERNAL_TERMS = [
  /\boplog\b/i,
  /\boutbox\b/i,
  /\bdead[- ]?letter\b/i,
  /\bcursor\b/i,
  /\bwatermark\b/i,
  /\bbootstrap\b/i,
  /\be2ee\s+epoch\b/i,
];

function collectStrings(value: unknown, prefix = ""): { key: string; text: string }[] {
  if (typeof value === "string") {
    return [{ key: prefix, text: value }];
  }
  if (value && typeof value === "object") {
    return Object.entries(value).flatMap(([k, v]) =>
      collectStrings(v, prefix ? `${prefix}.${k}` : k),
    );
  }
  return [];
}

describe("Device sync user-facing copy", () => {
  it("never exposes internal sync jargon in English UI strings", () => {
    const entries = collectStrings(enSync);
    const violations: string[] = [];

    for (const { key, text } of entries) {
      for (const pattern of BANNED_INTERNAL_TERMS) {
        if (pattern.test(text)) {
          violations.push(`${key}: "${text}" matched ${pattern}`);
        }
      }
    }

    expect(violations).toEqual([]);
  });
});
