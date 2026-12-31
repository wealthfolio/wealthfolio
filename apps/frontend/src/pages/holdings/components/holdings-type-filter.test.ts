import { HoldingType, QuoteMode } from "@/lib/constants";
import type { Holding } from "@/lib/types";
import deHoldings from "@/i18n/locales/de/holdings.json";
import enHoldings from "@/i18n/locales/en/holdings.json";
import enTaxonomies from "@/i18n/locales/en/taxonomies.json";
import esHoldings from "@/i18n/locales/es/holdings.json";
import frHoldings from "@/i18n/locales/fr/holdings.json";
import jaHoldings from "@/i18n/locales/ja/holdings.json";
import koHoldings from "@/i18n/locales/ko/holdings.json";
import zhHoldings from "@/i18n/locales/zh/holdings.json";
import zhTaxonomies from "@/i18n/locales/zh/taxonomies.json";
import zhHantHoldings from "@/i18n/locales/zh-Hant/holdings.json";
import { createInstance } from "i18next";
import { beforeAll, describe, expect, it } from "vitest";
import {
  CASH_HOLDING_TYPE_KEY,
  filterHoldingsByType,
  getHoldingTypeFilterOption,
  getHoldingTypeFilterValue,
  matchesHoldingTypeFilter,
  pruneHoldingTypes,
  toHoldingTypeFilter,
} from "./holdings-type-filter";

const i18n = createInstance();
beforeAll(async () => {
  await i18n.init({
    lng: "zh",
    fallbackLng: "en",
    resources: {
      en: { holdings: enHoldings, taxonomies: enTaxonomies },
      zh: { holdings: zhHoldings, taxonomies: zhTaxonomies },
    },
  });
});

function holding(
  id: string,
  holdingType: Holding["holdingType"],
  assetType?: { key: string; name: string },
): Holding {
  return {
    id,
    holdingType,
    accountId: "account-1",
    instrument: assetType
      ? {
          id: `asset-${id}`,
          symbol: id,
          currency: "USD",
          quoteMode: QuoteMode.MARKET,
          classifications: {
            assetType: {
              id: assetType.key,
              taxonomyId: "instrument_type",
              name: assetType.name,
              key: assetType.key,
              color: "#000000",
              sortOrder: 0,
              createdAt: "2026-08-18",
              updatedAt: "2026-08-18",
            },
            assetClasses: [],
            sectors: [],
            regions: [],
            customGroups: [],
          },
        }
      : undefined,
    quantity: 1,
    localCurrency: "USD",
    baseCurrency: "USD",
    marketValue: { local: 100, base: 100 },
    weight: 1,
    asOfDate: "2026-08-18",
  };
}

const stock = holding("stock", HoldingType.SECURITY, { key: "STOCK_COMMON", name: "Stock" });
const etf = holding("etf", HoldingType.SECURITY, { key: "ETF", name: "ETF" });
const cash = holding("cash", HoldingType.CASH);

describe("holdings type filters", () => {
  it("maps holdings to stable system taxonomy keys", () => {
    expect(getHoldingTypeFilterValue(cash)).toBe(CASH_HOLDING_TYPE_KEY);
    expect(getHoldingTypeFilterValue(etf)).toBe("ETF");
  });

  it("lists stocks added before and after 3.14.0 as one type", () => {
    const newStock = holding("new", HoldingType.SECURITY, {
      key: "EQUITY_SECURITY",
      name: "Stocks",
    });
    const digital = holding("btc", HoldingType.SECURITY, {
      key: "DIGITAL_ASSET",
      name: "Digital Assets",
    });
    const t = i18n.getFixedT("en");
    expect(getHoldingTypeFilterOption(stock, t)).toEqual(getHoldingTypeFilterOption(newStock, t));
    // A table filter saved by 3.13.1 still names the old type.
    expect(filterHoldingsByType([stock, newStock, etf], ["STOCK_COMMON"])).toEqual([
      stock,
      newStock,
    ]);
    // Saved selections naming the broader taxonomy key still match grouped holdings.
    expect(filterHoldingsByType([stock, newStock, etf], ["EQUITY_SECURITY"])).toEqual([
      stock,
      newStock,
    ]);
    expect(filterHoldingsByType([digital, etf], ["DIGITAL_ASSET"])).toEqual([digital]);
    expect(matchesHoldingTypeFilter(getHoldingTypeFilterValue(digital), ["DIGITAL_ASSET"])).toBe(
      true,
    );
    expect(matchesHoldingTypeFilter(getHoldingTypeFilterValue(newStock), ["EQUITY_SECURITY"])).toBe(
      true,
    );
    expect(matchesHoldingTypeFilter(getHoldingTypeFilterValue(stock), ["STOCK_COMMON"])).toBe(true);
  });

  it("ignores inherited Object properties for custom taxonomy keys", () => {
    const custom = holding("custom", HoldingType.SECURITY, {
      key: "constructor",
      name: "Constructor",
    });
    const t = i18n.getFixedT("en");
    expect(getHoldingTypeFilterValue(custom)).toBe("constructor");
    expect(getHoldingTypeFilterOption(custom, t)).toEqual({
      value: "constructor",
      label: "Constructor",
    });
    expect(filterHoldingsByType([custom, stock], ["constructor"])).toEqual([custom]);
  });

  it("uses existing holdings labels", () => {
    expect(getHoldingTypeFilterOption(stock, i18n.getFixedT("zh"))).toEqual({
      value: "STOCK_COMMON",
      label: zhHoldings.instrument_types.STOCK_COMMON,
    });
  });

  it.each([
    ["DEPOSITARY_RECEIPT", "ADR / GDR", "美国存托凭证 / 全球存托凭证"],
    ["FUND_CLOSED_END", "Closed-End Fund (CEF)", "封闭式基金（CEF）"],
    ["STOCK_PREFERRED", "Preferred Stock", "优先股"],
  ])("localizes %s through the taxonomy catalog", (key, name, label) => {
    const security = holding("security", HoldingType.SECURITY, { key, name });
    expect(getHoldingTypeFilterOption(security, i18n.getFixedT("zh"))).toEqual({
      value: key,
      label,
    });
  });

  it("keeps the stored name when a fallback category has been renamed", () => {
    const preferred = holding("preferred", HoldingType.SECURITY, {
      key: "STOCK_PREFERRED",
      name: "My preferred shares",
    });
    expect(getHoldingTypeFilterOption(preferred, i18n.getFixedT("zh"))).toEqual({
      value: "STOCK_PREFERRED",
      label: "My preferred shares",
    });
  });

  it("includes every holding when no asset type is selected", () => {
    expect(filterHoldingsByType([stock, etf, cash], [])).toEqual([stock, etf, cash]);
  });

  it("filters cash alongside taxonomy-backed asset types", () => {
    expect(filterHoldingsByType([stock, etf, cash], [CASH_HOLDING_TYPE_KEY])).toEqual([cash]);
    expect(filterHoldingsByType([stock, etf, cash], ["ETF", "STOCK_COMMON"])).toEqual([stock, etf]);
  });

  it("sends no backend filter when no type is selected", () => {
    expect(toHoldingTypeFilter([])).toBeUndefined();
  });

  it("sends cash balances through includeCash and keeps every key for securities", () => {
    // A security in a custom category keyed like the cash sentinel matches locally, so the
    // backend must keep the key too.
    expect(toHoldingTypeFilter(["ETF", CASH_HOLDING_TYPE_KEY])).toEqual({
      assetTypes: ["ETF", CASH_HOLDING_TYPE_KEY],
      includeCash: true,
    });
    expect(toHoldingTypeFilter(["CASH"])).toEqual({ assetTypes: ["CASH"], includeCash: false });
  });

  it("drops saved types the holdings no longer include", () => {
    const options = [
      { value: "STOCK", label: "Stock" },
      { value: CASH_HOLDING_TYPE_KEY, label: "Cash" },
    ];

    expect(pruneHoldingTypes(["STOCK", "OPTION", CASH_HOLDING_TYPE_KEY], options)).toEqual([
      "STOCK",
      CASH_HOLDING_TYPE_KEY,
    ]);
    expect(pruneHoldingTypes(["OPTION"], options)).toEqual([]);
  });

  it("sends every key of a grouped type to the backend", () => {
    // The backend matches keys exactly, so stocks added before and after 3.14.0 need both keys.
    expect(toHoldingTypeFilter(["STOCK_COMMON"])).toEqual({
      assetTypes: ["STOCK_COMMON", "EQUITY_SECURITY"],
      includeCash: false,
    });
    expect(toHoldingTypeFilter(["DIGITAL_ASSET", "ETF"])).toEqual({
      assetTypes: ["DIGITAL_ASSET", "ETF", "CRYPTO_NATIVE"],
      includeCash: false,
    });
  });

  it("matches nothing for an empty type key, as local filtering does", () => {
    const unnamed = holding("unnamed", HoldingType.SECURITY, { key: "", name: "Unnamed" });
    expect(filterHoldingsByType([unnamed, etf], [""])).toEqual([]);
    expect(toHoldingTypeFilter([""])).toEqual({ assetTypes: [], includeCash: false });
    expect(toHoldingTypeFilter(["ETF", ""])).toEqual({ assetTypes: ["ETF"], includeCash: false });
  });

  it("keeps cash balances distinct from securities classified as Cash Balance", () => {
    // "CASH" is a real instrument_type taxonomy key (the "Cash Balance" category), so
    // the synthetic cash pseudo-type must not reuse it.
    const cashBalanceFund = holding("mmf", HoldingType.SECURITY, {
      key: "CASH",
      name: "Cash Balance",
    });

    expect(getHoldingTypeFilterValue(cashBalanceFund)).not.toBe(CASH_HOLDING_TYPE_KEY);
    expect(filterHoldingsByType([cash, cashBalanceFund], [CASH_HOLDING_TYPE_KEY])).toEqual([cash]);
    expect(filterHoldingsByType([cash, cashBalanceFund], ["CASH"])).toEqual([cashBalanceFund]);
    const t = i18n.getFixedT("zh");
    expect(getHoldingTypeFilterOption(cashBalanceFund, t)).toEqual({
      value: "CASH",
      label: zhHoldings.instrument_types.CASH,
    });
    expect(getHoldingTypeFilterOption(cash, t)).toEqual({
      value: CASH_HOLDING_TYPE_KEY,
      label: zhHoldings.cash,
    });
  });

  it("defines the same system instrument types in every locale", () => {
    const englishKeys = Object.keys(enHoldings.instrument_types).sort();

    for (const locale of [
      deHoldings,
      esHoldings,
      frHoldings,
      jaHoldings,
      koHoldings,
      zhHoldings,
      zhHantHoldings,
    ]) {
      expect(Object.keys(locale.instrument_types).sort()).toEqual(englishKeys);
    }
  });

  it("labels the Cash Balance category distinctly from cash in every locale", () => {
    // The two are separate values now, so they must also read as separate things. Dropping
    // instrument_types.CASH would silently fall back to the English taxonomy name instead.
    for (const locale of [
      enHoldings,
      deHoldings,
      esHoldings,
      frHoldings,
      jaHoldings,
      koHoldings,
      zhHoldings,
      zhHantHoldings,
    ]) {
      expect(locale.instrument_types.CASH).toBeTruthy();
      expect(locale.instrument_types.CASH).not.toBe(locale.cash);
    }
  });
});
