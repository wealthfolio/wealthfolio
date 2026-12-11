import { expect, it } from "vitest";

import type { Payee } from "../types/payee";
import { payeeNamed, sameName, searchKey } from "./payee";

it("reads a name for search without case, apostrophes or punctuation", () => {
  expect(searchKey("  Café   NERO ")).toBe("café nero");
  expect(searchKey(" \t ")).toBe("");
  expect(searchKey("McDonald’s")).toBe("mcdonalds");
  expect(searchKey("7-Eleven")).toBe("7 eleven");
  expect(searchKey("AT&T, Disney+")).toBe("at&t disney+");
  expect(searchKey("Joe’s（Diner）")).toBe("joes diner");
  expect(searchKey("Café|Nord")).toBe("café nord");
});

it("reads two names as one only where the backend does", () => {
  expect(sameName("Joe's Diner", " JOES-diner ")).toBe(true);
  expect(sameName("Café|Nord", "café nord")).toBe(true);
  // The backend keeps these apart, so a hint must too.
  expect(sameName("مقهى﴿النخيل﴾", "مقهى النخيل")).toBe(false);
  expect(sameName("Corner Cafe", "Corner Café")).toBe(false);
  expect(sameName("Cafe\uFEFFNord", "Cafe Nord")).toBe(false);
});

it("finds another payee by name", () => {
  const payee = (id: string, name: string): Payee => ({ id, name, mergedIds: [] });
  const payees = [payee("a", "Corner Cafe"), payee("b", "Dentist")];
  expect(payeeNamed(payees, " corner  CAFE ")?.id).toBe("a");
  expect(payeeNamed(payees, "Corner-Cafe")?.id).toBe("a");
  expect(payeeNamed(payees, "Corner Cafe", "a")).toBeUndefined();
});
