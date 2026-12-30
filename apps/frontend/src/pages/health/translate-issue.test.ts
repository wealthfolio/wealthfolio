import { createFormatter } from "@wealthfolio/ui";
import { createInstance } from "i18next";
import { describe, expect, it } from "vitest";

import enHealth from "@/i18n/locales/en/health.json";
import frHealth from "@/i18n/locales/fr/health.json";
import itHealth from "@/i18n/locales/it/health.json";
import jaHealth from "@/i18n/locales/ja/health.json";
import koHealth from "@/i18n/locales/ko/health.json";
import nlHealth from "@/i18n/locales/nl/health.json";
import zhHealth from "@/i18n/locales/zh/health.json";
import zhHantHealth from "@/i18n/locales/zh-Hant/health.json";
import type { EngineActivityIssue } from "@/lib/types";
import enSettings from "@/i18n/locales/en/settings.json";
import frSettings from "@/i18n/locales/fr/settings.json";
import itSettings from "@/i18n/locales/it/settings.json";
import koSettings from "@/i18n/locales/ko/settings.json";
import nlSettings from "@/i18n/locales/nl/settings.json";
import zhHantSettings from "@/i18n/locales/zh-Hant/settings.json";
import {
  translateActivityReason,
  translateDiagnosticText,
  translateIssueText,
} from "./translate-issue";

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
      activity("MISSING_FX_RATE", {
        from: "USD",
        to: "EUR",
        date: "2025-01-06",
      }),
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
          health: {
            issues: { quote_sync_warning: { title_other: "資産{{count}}件" } },
          },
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

describe("diagnostic copy translations", () => {
  const diagnostic = (messageKey?: string, params?: Record<string, unknown>) => ({
    messageKey,
    params,
    title: "Backend title",
    explanation: "Backend explanation",
  });

  it("translates distinct presentations of the same diagnostic code", async () => {
    const t = await translator("fr");
    expect(translateDiagnosticText(t, diagnostic("stale_market_quote_outdated"), "title")).toBe(
      "Cours obsolète",
    );
    expect(translateDiagnosticText(t, diagnostic("stale_market_quote_warning"), "title")).toBe(
      "Mise à jour du cours nécessaire",
    );
    expect(translateDiagnosticText(t, diagnostic("price_missing_market_quote"), "title")).toBe(
      "Aucun cours de marché",
    );
    expect(translateDiagnosticText(t, diagnostic("valuation_missing_market_quote"), "title")).toBe(
      "Aucun cours utilisable",
    );
    expect(
      translateDiagnosticText(t, diagnostic("stale_manual_valuation", { days: 90 }), "explanation"),
    ).toContain("90 jours");
    expect(
      translateDiagnosticText(t, diagnostic("quote_sync_failed"), "explanation"),
    ).not.toContain("plusieurs reprises");
    expect(
      translateDiagnosticText(t, diagnostic("stale_fx_rate_outdated"), "explanation"),
    ).not.toContain("3 jours");
  });

  it.each([
    ["it", itHealth, itSettings],
    ["ko", koHealth, koSettings],
    ["nl", nlHealth, nlSettings],
    ["zh-Hant", zhHantHealth, zhHantSettings],
  ])("uses the actual Settings button name in %s", (_locale, health, settings) => {
    expect(health.diagnostics.preferred_provider_turned_off.explanation).toContain(
      settings.market_data_page.add_provider,
    );
  });

  it("interpolates the same localized provider name as the issue", async () => {
    const t = await translator("fr");
    const params = {
      providerId: "US_TREASURY_CALC",
      provider: enSettings.market_data_page.us_treasury_name,
    };
    expect(
      translateDiagnosticText(t, diagnostic("preferred_provider_turned_off", params), "title"),
    ).toBe(`${frSettings.market_data_page.us_treasury_name} est désactivé`);
    expect(
      translateDiagnosticText(
        t,
        diagnostic("preferred_provider_turned_off", params),
        "explanation",
      ),
    ).toContain(frSettings.market_data_page.us_treasury_name);
  });

  it("reuses issue copy and its parameters for generated fallback diagnostics", async () => {
    const t = await translator("fr");
    const fallback = diagnostic("issue:account_unconfigured", { count: 1 });
    expect(translateDiagnosticText(t, fallback, "title")).toBe(
      frHealth.issues.account_unconfigured.title_one.replace("{{count}}", "1"),
    );
    expect(translateDiagnosticText(t, fallback, "explanation")).toBe(
      frHealth.issues.account_unconfigured.message_one,
    );
    expect(
      translateDiagnosticText(
        t,
        diagnostic("issue:account_unconfigured", { count: 2 }),
        "explanation",
      ),
    ).toBe(frHealth.issues.account_unconfigured.message_other);
    expect(
      translateDiagnosticText(
        t,
        diagnostic("issue:data_missing_activity_currency", { count: 2 }),
        "title",
      ),
    ).toBe(frHealth.issues.data_missing_activity_currency.title_other.replace("{{count}}", "2"));
  });

  it.each([undefined, "future_diagnostic", "issue:future_issue", "__proto__"])(
    "keeps backend copy for missing or unknown keys (%s)",
    async (key) => {
      const t = await translator("fr");
      expect(translateDiagnosticText(t, diagnostic(key), "title")).toBe("Backend title");
      expect(translateDiagnosticText(t, diagnostic(key), "explanation")).toBe(
        "Backend explanation",
      );
    },
  );
});
