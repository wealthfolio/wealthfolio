import { createFormatter } from "@wealthfolio/ui";
import { createInstance } from "i18next";
import { describe, expect, it } from "vitest";

import enHealth from "@/i18n/locales/en/health.json";
import frHealth from "@/i18n/locales/fr/health.json";
import jaHealth from "@/i18n/locales/ja/health.json";
import koHealth from "@/i18n/locales/ko/health.json";
import zhHealth from "@/i18n/locales/zh/health.json";
import zhHantHealth from "@/i18n/locales/zh-Hant/health.json";
import type { EngineActivityIssue } from "@/lib/types";
import enSettings from "@/i18n/locales/en/settings.json";
import frSettings from "@/i18n/locales/fr/settings.json";
import { translateActivityReason, translateIssueText } from "./translate-issue";

const activity = (code: string, params?: Record<string, string>): EngineActivityIssue => ({
  activityId: "buy-1",
  kind: "REJECTED",
  message: "raw fallback message",
  reason: { code, params },
});

async function translator(language = "en") {
  const instance = createInstance();
  await instance.init({
    lng: language,
    fallbackLng: "en",
    load: "currentOnly",
    resources: {
      en: { health: enHealth, settings: enSettings },
      fr: { health: frHealth, settings: frSettings },
      ja: { health: jaHealth },
      ko: { health: koHealth },
      zh: { health: zhHealth },
      "zh-Hant": { health: zhHantHealth },
    },
  });
  return instance.getFixedT(language);
}

describe("activity reason translations", () => {
  it.each([
    ["MISSING_FX_RATE", { from: "USD", to: "GBp", date: "2025-01-06" }],
    ["CLOSE_BUY_WITHOUT_SHORT_POSITION", { asset: "aapl" }],
    ["SELL_SHORT_INTENT_REQUIRED", { asset: "aapl" }],
    ["CONVERSION_INSUFFICIENT_HOLDINGS", { asset: "aapl", requested: "15", held: "10" }],
    [
      "CONVERSION_CURRENCY_MISMATCH",
      { fromAsset: "a", fromCurrency: "USD", toAsset: "b", toCurrency: "EUR" },
    ],
    ["RETURN_OF_CAPITAL_AMOUNT_REQUIRED", undefined],
    ["SELL_WITHOUT_POSITION", { asset: "aapl" }],
    ["INSUFFICIENT_QUANTITY", { asset: "aapl", requested: "15", held: "10", excess: "5" }],
    ["MISSING_FINAL_CASH", undefined],
    ["OPTION_EXPIRY_NOT_OPTION", { asset: "rgld" }],
  ] as const)("translates %s", async (code, params) => {
    const result = translateActivityReason(
      await translator(),
      activity(code, params),
      createFormatter("en-US", "UTC"),
    );
    expect(result).not.toBe("raw fallback message");
    expect(result).not.toContain("{{");
    expect(result).not.toContain("activityReasons");
  });

  it("uses the selected language and locale for dates and quantities", async () => {
    const t = await translator("fr");
    const formatting = createFormatter("fr-FR", "America/Toronto");
    const fx = translateActivityReason(
      t,
      activity("MISSING_FX_RATE", { from: "USD", to: "EUR", date: "2025-01-06" }),
      formatting,
    );
    expect(fx).toContain("Aucun taux de change");
    expect(fx).toContain("6 janv. 2025");
    const quantity = translateActivityReason(
      t,
      activity("CONVERSION_INSUFFICIENT_HOLDINGS", {
        asset: "aapl",
        requested: "1000.5",
        held: "500",
      }),
      formatting,
    );
    expect(quantity).toContain(formatting.formatQuantity("1000.5"));
    expect(quantity).not.toContain("1000.5");
  });

  it.each([undefined, "FUTURE_REASON", "__proto__"])(
    "keeps the fallback for legacy or unknown reasons (%s)",
    async (code) => {
      const issue = activity(code ?? "");
      if (code === undefined) delete issue.reason;
      expect(translateActivityReason(await translator(), issue, createFormatter("en-US"))).toBe(
        issue.message,
      );
    },
  );
});

describe("single-asset Health issue titles", () => {
  const issue = (count: number) => ({
    code: "quote_sync_warning",
    params: { count, symbol: "AAPL" },
    title: "fallback title",
    message: "fallback message",
  });

  it.each([
    ["ja", "AAPLの同期に問題があります", "資産2件の同期に問題があります"],
    ["ko", "AAPL의 동기화 문제", "자산 2개의 동기화 문제"],
    ["zh", "AAPL 存在同步问题", "2 项资产存在同步问题"],
    ["zh-Hant", "AAPL 有同步問題", "2 項資產有同步問題"],
  ])("names one asset and counts multiple assets in %s", async (locale, singular, plural) => {
    const t = await translator(locale);
    expect(translateIssueText(t, issue(1), "title")).toBe(singular);
    expect(translateIssueText(t, issue(2), "title")).toBe(plural);
  });

  it("keeps the local title when the locale has no singular form", async () => {
    const instance = createInstance();
    await instance.init({
      lng: "ja",
      fallbackLng: "en",
      resources: {
        en: { health: enHealth },
        ja: {
          health: { issues: { quote_sync_warning: { title_other: "資産{{count}}件" } } },
        },
      },
    });

    expect(translateIssueText(instance.t, issue(1), "title")).toBe("資産1件");
  });
});

describe("turned-off provider issue", () => {
  const issue = (count: number, providerId: string, provider: string) => ({
    code: "quote_sync_provider_off",
    params: { count, symbol: "119551", provider, providerId },
    title: "fallback title",
    message: "fallback message",
  });

  it("names the asset for one and counts them for more", async () => {
    const t = await translator();
    expect(translateIssueText(t, issue(1, "AMFI", "AMFI"), "title")).toBe(
      "AMFI is turned off for 119551",
    );
    expect(translateIssueText(t, issue(2, "AMFI", "AMFI"), "title")).toBe(
      "AMFI is turned off for 2 assets",
    );
  });

  it("uses the provider name Market data settings shows", async () => {
    const t = await translator("fr");
    const message = translateIssueText(
      t,
      issue(1, "US_TREASURY_CALC", enSettings.market_data_page.us_treasury_name),
      "message",
    );
    expect(message).toContain(frSettings.market_data_page.us_treasury_name);
    expect(message).not.toContain(enSettings.market_data_page.us_treasury_name);
  });
});
