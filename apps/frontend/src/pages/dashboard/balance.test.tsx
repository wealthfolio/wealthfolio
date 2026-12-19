import { render, screen } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";
import Balance from "./balance";

const privacy = vi.hoisted(() => ({ hidden: false }));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: privacy.hidden }),
}));

vi.mock("@number-flow/react", () => ({
  default: ({
    value,
    locales,
    format,
  }: {
    value: number;
    locales?: string;
    format?: Intl.NumberFormatOptions;
  }) => (
    <span
      data-testid="visible-balance-locale"
      data-fraction-digits={format?.maximumFractionDigits}
      data-formatted-value={new Intl.NumberFormat(locales, format).format(value)}
    >
      {locales}
    </span>
  ),
}));

describe("Balance", () => {
  it("passes the selected formatting locale to the visible number", () => {
    render(
      <FormattingProvider locale="DE">
        <Balance targetValue={1234.56} currency="EUR" displayCurrency />
      </FormattingProvider>,
    );

    expect(screen.getByTestId("visible-balance-locale")).toHaveTextContent("de-DE");
  });

  // ar-EG writes its own digits; ar-AE writes 0-9 with an Arabic unit.
  it.each([
    { locale: "ar-EG", compact: false, shown: "١٢٬٣٧٠٫٦٧ US$" },
    { locale: "ar-AE", compact: true, shown: "12.4 ألف US$" },
  ])(
    "shows a $locale balance the animated number would garble as text",
    ({ locale, compact, shown }) => {
      render(
        <FormattingProvider locale={locale} timezone="UTC">
          <Balance targetValue={12370.67} currency="USD" displayCurrency compact={compact} />
        </FormattingProvider>,
      );

      expect(screen.queryByTestId("visible-balance-locale")).toBeNull();
      expect(
        screen.getByTestId("portfolio-balance").querySelector("[aria-hidden]"),
      ).toHaveTextContent(shown);
      expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent(shown);
    },
  );

  it("keeps a negative Arabic balance's sign with its digits, and the currency readable", () => {
    render(
      <FormattingProvider locale="ar-AE" timezone="UTC">
        <Balance targetValue={-12370.67} currency="USD" displayCurrency compact />
      </FormattingProvider>,
    );

    const shown = screen.getByTestId("portfolio-balance").querySelector("[aria-hidden]");
    expect(shown).toHaveTextContent(/-.?12\.4 ألف US\$/);
    // jsdom has no text layout: left to right, the unit lands between the sign and the digits.
    expect(shown).toHaveAttribute("dir", "rtl");
    expect(shown?.querySelector("bdi")).toHaveTextContent(/^US\$$/);
  });

  it("formats each currency in its own region", () => {
    const { unmount } = render(
      <FormattingProvider locale="US" currencyFormattingRegions={{ INR: "IN" }}>
        <Balance targetValue={1234567.89} currency="INR" displayCurrency />
      </FormattingProvider>,
    );

    expect(screen.getByTestId("visible-balance-locale")).toHaveTextContent("en-IN");
    expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent("₹12,34,567.89");
    unmount();

    render(
      <FormattingProvider locale="US" currencyFormattingRegions={{ INR: "IN" }}>
        <Balance targetValue={1234567.89} currency="USD" displayCurrency />
      </FormattingProvider>,
    );

    expect(screen.getByTestId("visible-balance-locale")).toHaveTextContent("en-US");
    expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent("$1,234,567.89");
  });

  it("shows each currency's minor units", () => {
    const { unmount } = render(
      <FormattingProvider locale="US">
        <Balance targetValue={1234.56} currency="JPY" displayCurrency />
      </FormattingProvider>,
    );

    expect(screen.getByTestId("visible-balance-locale")).toHaveAttribute(
      "data-fraction-digits",
      "0",
    );
    expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent("¥1,235");
    unmount();

    render(
      <FormattingProvider locale="US">
        <Balance targetValue={1.2345} currency="KWD" displayCurrency />
      </FormattingProvider>,
    );

    expect(screen.getByTestId("visible-balance-locale")).toHaveAttribute(
      "data-fraction-digits",
      "3",
    );
    expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent("KWD 1.235");
  });

  it("marks a foreign dollar the way the region does, as every other amount does", () => {
    render(
      <FormattingProvider locale="CA">
        <Balance targetValue={1234.56} currency="USD" displayCurrency />
      </FormattingProvider>,
    );
    expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent("US$1,234.56");
  });

  it.each([
    { locale: "GB", currency: "USD", expected: "US$•••••••" },
    { locale: "DE", currency: "EUR", expected: "••••••• €" },
  ])(
    "hides a $currency balance in $locale with the symbol it shows",
    ({ locale, currency, expected }) => {
      privacy.hidden = true;
      try {
        render(
          <FormattingProvider locale={locale}>
            <Balance targetValue={1234.56} currency={currency} displayCurrency />
          </FormattingProvider>,
        );
        expect(screen.getByTestId("portfolio-balance").textContent).toBe(expected);
      } finally {
        privacy.hidden = false;
      }
    },
  );

  it.each([
    { currency: "JPY", value: -0.4, expected: "¥0" },
    { currency: "JPY", value: 0.4, expected: "¥0" },
    { currency: "USD", value: -0.004, expected: "$0.00" },
    { currency: "JPY", value: -0.5, expected: "-¥1" },
  ])(
    "rounds $value $currency consistently without negative zero",
    ({ currency, value, expected }) => {
      render(
        <FormattingProvider locale="US">
          <Balance targetValue={value} currency={currency} displayCurrency />
        </FormattingProvider>,
      );
      expect(screen.getByTestId("visible-balance-locale")).toHaveAttribute(
        "data-formatted-value",
        expected,
      );
      expect(screen.getByTestId("portfolio-balance-value")).toHaveTextContent(expected);
    },
  );
});
