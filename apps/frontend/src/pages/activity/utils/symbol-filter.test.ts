import type { Asset } from "@/lib/types";
import { describe, expect, it } from "vitest";
import { buildSymbolFilterOptions, keepListedAssetIds } from "./symbol-filter";

function asset(id: string, fields: Partial<Asset>): Asset {
  return {
    id,
    kind: "INVESTMENT",
    quoteMode: "MARKET",
    quoteCcy: "USD",
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    ...fields,
  };
}

describe("buildSymbolFilterOptions", () => {
  it("labels each asset with its ticker and name, in label order", () => {
    expect(
      buildSymbolFilterOptions([
        asset("2", { displayCode: "V", name: "Visa Inc." }),
        asset("1", { displayCode: "AAPL", name: "Apple Inc." }),
        asset("3", { displayCode: "GOLD", name: "GOLD" }),
        asset("4", { name: "My private fund" }),
      ]),
    ).toEqual([
      { value: "1", label: "AAPL · Apple Inc.", badgeLabel: "AAPL" },
      { value: "3", label: "GOLD", badgeLabel: "GOLD" },
      { value: "4", label: "My private fund", badgeLabel: "My private fund" },
      { value: "2", label: "V · Visa Inc.", badgeLabel: "V" },
    ]);
  });

  it("tells apart assets that share a ticker and name", () => {
    const shop = { displayCode: "SHOP", name: "Shopify Inc." };
    expect(
      buildSymbolFilterOptions([
        asset("us", { ...shop, exchangeName: "NYSE" }),
        asset("ca", { ...shop, instrumentExchangeMic: "XTSE", quoteCcy: "CAD" }),
      ]).map((option) => option.label),
    ).toEqual(["SHOP · Shopify Inc. (NYSE, USD)", "SHOP · Shopify Inc. (XTSE, CAD)"]);
  });
});

describe("keepListedAssetIds", () => {
  const options = buildSymbolFilterOptions([asset("a", { displayCode: "A" })]);

  it("drops ids without an option", () => {
    expect(keepListedAssetIds(["a", "gone"], options)).toEqual(["a"]);
  });

  it("returns the same array when every id is listed", () => {
    const ids = ["a"];
    expect(keepListedAssetIds(ids, options)).toBe(ids);
  });
});
