import { expect, it } from "vitest";

import type { Payee, PayeeUsage } from "../types/payee";
import { normalizePayeeName, payeeNamed, suggestPayeeMerges } from "./payee";

// The same table as `names_compare_without_case_punctuation_or_extra_spaces`
// in crates/spending/src/payees/mod.rs.
it.each([
  ["  Café   NERO ", "café nero"],
  ["Cafe*3021", "cafe 3021"],
  [" \t ", ""],
  ["Joe's Diner", "joes diner"],
  ["JOES DINER", "joes diner"],
  ["Joe’s Diner", "joes diner"],
  ["Amazon.com", "amazon com"],
  ["7-Eleven", "7 eleven"],
  ["Disney+", "disney+"],
  ["AT&T", "at&t"],
  ["-- ** --", ""],
  ["ＳＨＯＰ １２３", "ｓｈｏｐ １２３"],
  ["مقهى، النخيل", "مقهى النخيل"],
  // A combining accent stays on its letter, so a name written decomposed
  // keeps its accent and is no other name.
  ["Mãi", "mãi"],
  ["Mái", "mái"],
  ["Mãi", "mãi"],
  ["Mái", "mái"],
  // A Japanese voicing mark, written apart: かぎ is not かき.
  ["かぎ", "かぎ"],
  ["かき", "かき"],
  // Every script's marks stay: a Devanagari nukta, written apart.
  ["नमक़", "नमक़"],
  ["नमक", "नमक"],
  // Full-width punctuation is a space.
  ["Joe’s（Diner）", "joes diner"],
  // Letters and numbers in punctuation blocks stay.
  ["\u4f50\u3005\u6728", "\u4f50\u3005\u6728"],
  ["Caf\u00e9 \u00b5", "caf\u00e9 \u00b5"],
  ["Studio\u00b2", "studio\u00b2"],
  ["\u0645\u06cc\u200c\u0631\u0648\u0645", "\u0645\u06cc\u200c\u0631\u0648\u0645"],
])("compares %j as the backend does", (name, normalized) => {
  expect(normalizePayeeName(name)).toBe(normalized);
});

const payee = (id: string, name: string, brandKey?: string): Payee => ({
  id,
  name,
  brandKey,
  mergedIds: [],
});
const pairs = (payees: Payee[], counts: Record<string, number> = {}) =>
  suggestPayeeMerges(
    payees,
    new Map(
      Object.entries(counts).map(([id, transactionCount]) => [
        id,
        { transactionCount } as PayeeUsage,
      ]),
    ),
  ).map(({ source, target }) => [source.id, target.id]);

it("suggests merging payees with one brand or one name into the most used", () => {
  const payees = [
    payee("a", "Netflix", "netflix"),
    payee("b", "Netflix Intl", "netflix"),
    payee("c", " NETFLIX  intl"),
    payee("d", "Corner Cafe"),
    payee("e", "Other", "ikea"),
  ];
  expect(pairs(payees)).toEqual([["b", "a"]]);
  expect(pairs(payees, { b: 3, a: 1 })).toEqual([
    ["a", "b"],
    ["c", "b"],
  ]);
  expect(pairs([payee("a", "One"), payee("b", "Two")])).toEqual([]);
});

it("finds another payee by name", () => {
  const payees = [payee("a", "Corner Cafe"), payee("b", "Dentist")];
  expect(payeeNamed(payees, " corner  CAFE ")?.id).toBe("a");
  expect(payeeNamed(payees, "Corner Cafe", "a")).toBeUndefined();
});
