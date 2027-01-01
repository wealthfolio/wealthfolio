import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SUPPORTED_LOCALES } from "@/i18n/locales";
import { OnboardingStep2 } from "./onboarding-step2";

const mocks = vi.hoisted(() => ({
  settings: { language: "en" } as {
    language: string;
    baseCurrency?: string;
    formattingRegion?: string;
  },
  updateSettings: vi.fn(() => Promise.resolve()),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: mocks.settings,
    updateSettings: mocks.updateSettings,
  }),
}));

function renderStep2(language = "en", settings: Partial<typeof mocks.settings> = {}) {
  mocks.settings = { language, ...settings };
  return render(<OnboardingStep2 onNext={vi.fn()} onValidityChange={vi.fn()} />);
}

function mockBrowserLocale(locale: string) {
  vi.spyOn(navigator, "language", "get").mockReturnValue(locale);
}

function currencyChips() {
  return screen.getAllByTestId(/^currency-.*-button$/).map((button) => button.textContent);
}

function expectCurrencySelected(currency: string, selected = true) {
  const button = screen.getByRole("button", { name: currency });
  expect(button).toHaveClass(selected ? "border-primary" : "border-border");
  expect(button).toHaveAttribute("aria-pressed", String(selected));
}

afterEach(() => {
  vi.restoreAllMocks();
  document.documentElement.dir = "";
});

describe("OnboardingStep2 language picker", () => {
  it("shows only the popular languages as chips", () => {
    renderStep2();

    for (const code of ["en", "fr", "de", "es", "zh", "ja", "ko"]) {
      expect(screen.getByTestId(`language-${code}-button`)).toBeInTheDocument();
    }
    // Everything else lives behind the "Other" chip.
    expect(screen.queryByTestId("language-pt-button")).not.toBeInTheDocument();
    expect(screen.queryByTestId("language-it-button")).not.toBeInTheDocument();
  });

  it("lists every supported locale in the overlay", async () => {
    const user = userEvent.setup();
    renderStep2();

    await user.click(screen.getAllByRole("button", { name: /other/i })[0]);

    for (const locale of SUPPORTED_LOCALES) {
      expect(screen.getAllByTestId(`language-${locale.code}-button`).length).toBeGreaterThan(0);
    }
    // A popular language now appears both as a chip and as an overlay row.
    expect(screen.getAllByTestId("language-en-button")).toHaveLength(2);
  });

  it("filters the overlay and reports when nothing matches", async () => {
    const user = userEvent.setup();
    renderStep2();

    await user.click(screen.getAllByRole("button", { name: /other/i })[0]);
    const search = screen.getByPlaceholderText("Search languages...");

    await user.type(search, "portug");
    expect(screen.getByTestId("language-pt-button")).toBeInTheDocument();
    expect(screen.queryByTestId("language-it-button")).not.toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "zzzz");
    expect(screen.getByText("No languages found")).toBeInTheDocument();
  });

  it("substitutes the selected language into the chips when it is not popular", () => {
    renderStep2("pt");

    expect(screen.getByTestId("language-pt-button")).toBeInTheDocument();
    // It takes the last popular slot rather than growing the row.
    expect(screen.queryByTestId("language-ko-button")).not.toBeInTheDocument();
    expect(screen.getByTestId("language-en-button")).toBeInTheDocument();
  });
});

describe("OnboardingStep2 currency guess", () => {
  it.each([
    ["en-IN", "INR"],
    ["en-SG", "SGD"],
    ["en-NZ", "NZD"],
    ["en-ZA", "ZAR"],
    ["en-IE", "EUR"],
    ["de-CH", "CHF"],
    ["fr-CH", "CHF"],
    ["und-CH", "CHF"],
    ["es-AR", "ARS"],
    ["es-CO", "COP"],
    ["es-CL", "CLP"],
    ["ar-SA", "SAR"],
    ["ar-AE", "AED"],
    ["ar-EG", "EGP"],
    ["pl-PL", "PLN"],
    ["sv-SE", "SEK"],
    ["tr-TR", "TRY"],
    ["da-DK", "DKK"],
    ["nb-NO", "NOK"],
    ["cs-CZ", "CZK"],
    ["hu-HU", "HUF"],
    ["th-TH", "THB"],
    ["ro-RO", "RON"],
    ["bg-BG", "EUR"],
    ["hr-HR", "EUR"],
    ["en-BY", "BYN"],
    ["en-LS", "LSL"],
    ["zh-Hant-HK", "HKD"],
    ["zh-Hant-MO", "MOP"],
    ["zh-Hans-TW", "TWD"],
    ["en_US", "USD"],
    ["en-GB", "GBP"],
    ["en-CA", "CAD"],
    ["en-AU", "AUD"],
    ["fr-CA", "CAD"],
    ["es-MX", "MXN"],
    ["pt-BR", "BRL"],
    ["pt-PT", "EUR"],
  ])("guesses %s as %s from the country", (locale, currency) => {
    mockBrowserLocale(locale);
    renderStep2();

    expectCurrencySelected(currency);
    expect(currencyChips()[0]).toBe(currency);
  });

  it.each([
    ["de", "EUR"],
    ["fr", "EUR"],
    ["es", "EUR"],
    ["it", "EUR"],
    ["ja", "JPY"],
    ["ko", "KRW"],
    ["ru", "RUB"],
    ["nl", "EUR"],
    ["pl", "PLN"],
    ["sv", "SEK"],
    ["tr", "TRY"],
    ["pt", "BRL"],
    ["da", "DKK"],
    ["nb", "NOK"],
    ["no", "NOK"],
    ["cs", "CZK"],
    ["hu", "HUF"],
    ["th", "THB"],
    ["el", "EUR"],
    ["uk", "UAH"],
    ["ar", "USD"],
    ["ar-XX", "USD"],
    ["ar-419", "USD"],
    ["hi", "INR"],
    ["zh", "CNY"],
    ["zh-Hant", "TWD"],
    ["zh-Hans", "CNY"],
    ["zh-Hant-XX", "TWD"],
    ["de-XX", "EUR"],
    ["es-419", "EUR"],
  ])("guesses %s as %s from the language and script", (locale, currency) => {
    mockBrowserLocale(locale);
    renderStep2();

    expectCurrencySelected(currency);
    expect(currencyChips()[0]).toBe(currency);
  });

  it("uses navigator.languages when navigator.language is empty", () => {
    mockBrowserLocale("");
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-IN"]);
    renderStep2();

    expectCurrencySelected("INR");
  });

  it.each([
    "en",
    "en-XX",
    "en-001",
    "en-Latn",
    "en-Shaw",
    "und",
    "und-XX",
    "und-Hant",
    "es-CU",
    "en-CW",
    "en-ZW",
    "ar-CU",
    "rw",
    "sn",
    "xx",
    "de-!",
    "zh-Hant-!",
  ])("offers no currency for %s", (locale) => {
    mockBrowserLocale(locale);
    renderStep2();

    const currencies = ["USD", "CAD", "EUR", "GBP"];
    expect(currencyChips()).toEqual(currencies);
    for (const currency of currencies) {
      expectCurrencySelected(currency, false);
    }
  });

  it("shows the guess first and popular currencies unselected", () => {
    mockBrowserLocale("en-IN");
    renderStep2();

    expect(currencyChips()).toEqual(["INR", "USD", "CAD", "EUR"]);
    expectCurrencySelected("USD", false);
    expectCurrencySelected("EUR", false);
  });

  it("keeps the guess first when it is already popular", () => {
    mockBrowserLocale("en-IE");
    renderStep2();

    expect(currencyChips()).toEqual(["EUR", "USD", "CAD", "GBP"]);
  });

  it("keeps the guess first in RTL", () => {
    document.documentElement.dir = "rtl";
    mockBrowserLocale("en-IN");
    renderStep2();

    expect(currencyChips()).toEqual(["INR", "USD", "CAD", "EUR"]);
    expectCurrencySelected("INR");
  });

  it("keeps a saved currency selected without hiding the guess", () => {
    mockBrowserLocale("de-CH");
    renderStep2("en", { baseCurrency: "JPY" });

    expect(currencyChips()).toEqual(["CHF", "USD", "CAD", "JPY"]);
    expectCurrencySelected("CHF", false);
    expectCurrencySelected("JPY");
  });

  it("uses the browser locale initially even when a formatting region is saved", () => {
    mockBrowserLocale("en-IN");
    renderStep2("en", { formattingRegion: "CH" });

    expectCurrencySelected("INR");
    expect(currencyChips()[0]).toBe("INR");
  });

  it.each([
    ["IN", "INR"],
    ["CH", "CHF"],
    ["RO", "RON"],
    ["BG", "EUR"],
  ])("updates the guess when formatting region %s is selected", async (region, currency) => {
    const user = userEvent.setup();
    mockBrowserLocale("en-US");
    renderStep2();

    await user.click(screen.getAllByRole("button", { name: /other/i })[1]);
    await user.click(screen.getByText(region, { exact: true }));

    expectCurrencySelected(currency);
    expect(currencyChips()[0]).toBe(currency);
  });

  it("does not replace a manually selected currency when the region changes", async () => {
    const user = userEvent.setup();
    mockBrowserLocale("en-IN");
    renderStep2();

    await user.click(screen.getByRole("button", { name: "EUR" }));
    await user.click(screen.getAllByRole("button", { name: /other/i })[1]);
    await user.click(screen.getByText("CH", { exact: true }));

    expectCurrencySelected("EUR");
    expect(currencyChips()[0]).toBe("INR");
    expect(screen.queryByRole("button", { name: "CHF" })).not.toBeInTheDocument();
  });
});
