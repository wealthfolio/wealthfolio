import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import { reactInterpolation } from "@/i18n/interpolation";

import enAccount from "@/i18n/locales/en/account.json";
import enActivity from "@/i18n/locales/en/activity.json";
import enAi from "@/i18n/locales/en/ai.json";
import enAllocation from "@/i18n/locales/en/allocation.json";
import enAsset from "@/i18n/locales/en/asset.json";
import enAuth from "@/i18n/locales/en/auth.json";
import enCommon from "@/i18n/locales/en/common.json";
import enConnect from "@/i18n/locales/en/connect.json";
import enDashboard from "@/i18n/locales/en/dashboard.json";
import enGoals from "@/i18n/locales/en/goals.json";
import enHealth from "@/i18n/locales/en/health.json";
import enHoldings from "@/i18n/locales/en/holdings.json";
import enIncome from "@/i18n/locales/en/income.json";
import enInsights from "@/i18n/locales/en/insights.json";
import enOnboarding from "@/i18n/locales/en/onboarding.json";
import enPerformance from "@/i18n/locales/en/performance.json";
import enSettings from "@/i18n/locales/en/settings.json";
import enSpending from "@/i18n/locales/en/spending.json";
import enSync from "@/i18n/locales/en/sync.json";
import enTaxonomies from "@/i18n/locales/en/taxonomies.json";
import enUi from "@/i18n/locales/en/ui.json";

// Initialize i18next synchronously with English resources so `t()` returns real
// copy (not raw keys) in tests. Uses eager (non-lazy) resources; no Suspense so
// tests render synchronously.
if (!i18n.isInitialized) {
  void i18n.use(initReactI18next).init({
    lng: "en",
    fallbackLng: "en",
    ns: [
      "common",
      "taxonomies",
      "dashboard",
      "holdings",
      "activity",
      "performance",
      "account",
      "settings",
      "goals",
      "income",
      "insights",
      "asset",
      "spending",
      "ui",
      "ai",
      "allocation",
      "onboarding",
      "auth",
      "health",
      "sync",
      "connect",
    ],
    defaultNS: "common",
    resources: {
      en: {
        account: enAccount,
        activity: enActivity,
        common: enCommon,
        taxonomies: enTaxonomies,
        dashboard: enDashboard,
        goals: enGoals,
        holdings: enHoldings,
        income: enIncome,
        performance: enPerformance,
        settings: enSettings,
        insights: enInsights,
        asset: enAsset,
        spending: enSpending,
        ui: enUi,
        ai: enAi,
        allocation: enAllocation,
        onboarding: enOnboarding,
        auth: enAuth,
        health: enHealth,
        sync: enSync,
        connect: enConnect,
      },
    },
    interpolation: reactInterpolation(i18n),
    react: { useSuspense: false },
  });
}
