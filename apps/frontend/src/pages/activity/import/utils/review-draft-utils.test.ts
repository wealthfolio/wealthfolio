import { describe, it, expect } from "vitest";
import {
  parseNumericValue,
  parseSignedNumericValue,
  toNumber,
  hasPositiveValue,
  hasNonZeroValue,
} from "./review-draft-utils";

describe("parseNumericValue", () => {
  const auto = "auto";
  const none = "none";

  describe("signed value handling", () => {
    it("should preserve signs when requested", () => {
      expect(parseSignedNumericValue("-58.22", auto, none)).toBe("-58.22");
      expect(parseSignedNumericValue("-$1,234.56", auto, none)).toBe("-1234.56");
      expect(parseSignedNumericValue("(100.50)", auto, none)).toBe("-100.50");
      expect(parseSignedNumericValue("58.22", auto, none)).toBe("58.22");
    });
  });

  describe("absolute value handling", () => {
    it("should return absolute value for negative numbers", () => {
      expect(parseNumericValue("-58.22", auto, none)).toBe("58.22");
      expect(parseNumericValue("-1000", auto, none)).toBe("1000");
      expect(parseNumericValue("-0.5", auto, none)).toBe("0.5");
    });

    it("should return absolute value for negative currency amounts", () => {
      expect(parseNumericValue("-$58.22", auto, none)).toBe("58.22");
      expect(parseNumericValue("-$1,234.56", auto, none)).toBe("1234.56");
    });

    it("should return absolute value for parenthesized negatives", () => {
      expect(parseNumericValue("(100.50)", auto, none)).toBe("100.50");
      expect(parseNumericValue("($1,234.56)", auto, none)).toBe("1234.56");
    });

    it("should keep positive values unchanged", () => {
      expect(parseNumericValue("58.22", auto, none)).toBe("58.22");
      expect(parseNumericValue("$190.00", auto, none)).toBe("190.00");
      expect(parseNumericValue("1,234.56", auto, none)).toBe("1234.56");
    });

    it("should handle zero", () => {
      expect(parseNumericValue("0", auto, none)).toBe("0");
      expect(parseNumericValue("0.00", auto, none)).toBe("0.00");
    });
  });

  describe("decimal/thousands separators", () => {
    it("should handle comma as decimal separator", () => {
      expect(parseNumericValue("1.234,56", ",", ".")).toBe("1234.56");
      expect(parseNumericValue("-1.234,56", ",", ".")).toBe("1234.56");
    });

    it("should handle dot as decimal separator", () => {
      expect(parseNumericValue("1,234.56", ".", ",")).toBe("1234.56");
    });

    it("should auto-detect decimal separator", () => {
      // Both present: last one is decimal
      expect(parseNumericValue("1.234,56", auto, auto)).toBe("1234.56");
      expect(parseNumericValue("1,234.56", auto, auto)).toBe("1234.56");
    });
  });

  describe("edge cases", () => {
    it("should return undefined for empty/invalid values", () => {
      expect(parseNumericValue("", auto, none)).toBeUndefined();
      expect(parseNumericValue("   ", auto, none)).toBeUndefined();
      expect(parseNumericValue(undefined, auto, none)).toBeUndefined();
      expect(parseNumericValue("-", auto, none)).toBeUndefined();
      expect(parseNumericValue("+", auto, none)).toBeUndefined();
    });

    it("should handle scientific notation", () => {
      expect(parseNumericValue("1.5e3", auto, none)).toBe("1.5e3");
      expect(parseNumericValue("-1.5e3", auto, none)).toBe("1.5e3");
    });
  });

  describe.each(["auto", ".", ","])("trailing decimal exponents with decimal %s", (decimal) => {
    it.each([
      ["1.e3", 1000],
      ["1.e+3", 1000],
      ["1,e3", 1000],
      ["1,e+3", 1000],
      ["-1.e3", -1000],
      ["(1,e+3)", -1000],
      ["1.E-3", 0.001],
      ["1,E-3", 0.001],
    ])("preserves the exponent and value of %s", (input, expected) => {
      const signed = parseSignedNumericValue(input, decimal, "auto");
      expect(signed).toMatch(/e[+-]?\d+$/i);
      expect(Number(signed)).toBe(expected);
      expect(Number(parseNumericValue(input, decimal, "auto"))).toBe(Math.abs(expected));
    });

    it.each([".e3", ",e3", "EUR.e3"])("rejects %s without a numeric mantissa", (input) => {
      expect(parseSignedNumericValue(input, decimal, "auto")).toBeUndefined();
    });
  });
});

describe("toNumber", () => {
  it("should parse numeric strings", () => {
    expect(toNumber("123.45")).toBe(123.45);
    expect(toNumber("0")).toBe(0);
  });

  it("should pass through numbers", () => {
    expect(toNumber(42)).toBe(42);
  });

  it("should return undefined for non-numeric values", () => {
    expect(toNumber(null)).toBeUndefined();
    expect(toNumber(undefined)).toBeUndefined();
    expect(toNumber("")).toBeUndefined();
    expect(toNumber("abc")).toBeUndefined();
    expect(toNumber(Infinity)).toBeUndefined();
  });
});

describe("hasPositiveValue", () => {
  it("should return true for positive values", () => {
    expect(hasPositiveValue("58.22")).toBe(true);
    expect(hasPositiveValue(1)).toBe(true);
    expect(hasPositiveValue("0.01")).toBe(true);
  });

  it("should return false for zero, negative, or missing values", () => {
    expect(hasPositiveValue("0")).toBe(false);
    expect(hasPositiveValue("-5")).toBe(false);
    expect(hasPositiveValue(0)).toBe(false);
    expect(hasPositiveValue(null)).toBe(false);
    expect(hasPositiveValue(undefined)).toBe(false);
    expect(hasPositiveValue("")).toBe(false);
  });
});

describe("hasNonZeroValue", () => {
  it("should return true for non-zero values", () => {
    expect(hasNonZeroValue("58.22")).toBe(true);
    expect(hasNonZeroValue("-5")).toBe(true);
    expect(hasNonZeroValue(1)).toBe(true);
  });

  it("should return false for zero or missing values", () => {
    expect(hasNonZeroValue("0")).toBe(false);
    expect(hasNonZeroValue(0)).toBe(false);
    expect(hasNonZeroValue(null)).toBe(false);
    expect(hasNonZeroValue(undefined)).toBe(false);
  });
});
