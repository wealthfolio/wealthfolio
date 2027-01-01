import { expect, it } from "vitest";
import { convert, displayRates } from "./display-rates";

it("offers a common currency even for a base-only account", () => {
  const rates = displayRates("USD", [
    { fromCurrency: "USD", toCurrency: "EUR", rate: 0.9, timestamp: "2026-01-01" },
    { fromCurrency: "ARS", toCurrency: "USD", rate: 0.001, timestamp: "2026-01-02" },
    { fromCurrency: "USD", toCurrency: "ARS", rate: 900, timestamp: "2026-01-01" },
    { fromCurrency: "GBP", toCurrency: "USD", rate: 0, timestamp: "2026-01-01" },
  ]);
  expect(rates.map((rate) => rate.currency)).toEqual(["USD", "ARS", "EUR"]);
  expect(convert(2, rates[1])).toBe(2000);
  expect(convert(-2, rates[2])).toBe(-1.8);
  expect(convert(null, rates[1])).toBeNull();
  expect(convert(2)).toBe(2);
});

it("normalizes currency codes and orders quotes by instant across offsets", () => {
  expect(
    displayRates("uSd", [
      { fromCurrency: "usd", toCurrency: "ars", rate: 800, timestamp: "2026-01-02T01:00:00+03:00" },
      { fromCurrency: "ArS", toCurrency: "USD", rate: 0.001, timestamp: "2026-01-01T23:00:00Z" },
      { fromCurrency: "usd", toCurrency: "USD", rate: 2, timestamp: "2026-01-03" },
    ]),
  ).toEqual([
    { currency: "USD", factor: 1 },
    { currency: "ARS", factor: 1000 },
  ]);
});

it("prefers dated rates and retains an undated fallback", () => {
  expect(
    displayRates("USD", [
      { fromCurrency: "USD", toCurrency: "ARS", rate: 500 },
      { fromCurrency: "USD", toCurrency: "ARS", rate: 600, timestamp: "invalid" },
      { fromCurrency: "USD", toCurrency: "ARS", rate: 700, timestamp: "2026-01-01" },
      { fromCurrency: "USD", toCurrency: "CAD", rate: 1.5, timestamp: null },
    ]),
  ).toEqual([
    { currency: "USD", factor: 1 },
    { currency: "ARS", factor: 700 },
    { currency: "CAD", factor: 1.5 },
  ]);
});

it("accepts desktop decimal strings and prefers the latest valid quote in either direction", () => {
  expect(
    displayRates("USD", [
      { fromCurrency: "USD", toCurrency: "EUR", rate: "0.91" },
      { fromCurrency: "ARS", toCurrency: "USD", rate: "0.001", timestamp: "2026-01-01" },
      { fromCurrency: "USD", toCurrency: "ARS", rate: "1100.50", timestamp: "2026-01-02" },
      { fromCurrency: "USD", toCurrency: "ARS", rate: "invalid", timestamp: "2026-01-03" },
      { fromCurrency: "GBP", toCurrency: "USD", rate: "1.25" },
    ]),
  ).toEqual([
    { currency: "USD", factor: 1 },
    { currency: "ARS", factor: 1100.5 },
    { currency: "EUR", factor: 0.91 },
    { currency: "GBP", factor: 0.8 },
  ]);
});
