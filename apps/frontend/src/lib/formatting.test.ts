// @vitest-environment jsdom
import {
  createAmountFormatting,
  createFormatter,
  dateFnsLocaleFor,
  formatAmount,
  formatCompactAmount,
  formatCurrencySymbol,
  formatPercent,
  formatPrice,
  formatQuantity,
  parseDateTimeInTimezone,
  parseLocalizedDecimalString,
  parseLocalizedDate,
  parseLocalizedNumber,
  resolveFormattingLocale,
} from "@wealthfolio/ui";
import { format } from "date-fns";
import { zhTW } from "date-fns/locale";
import { describe, expect, it, vi } from "vitest";
import { formatOptionSubtitle } from "./occ-symbol";

describe("locale formatting", () => {
  it("fails clearly for missing or invalid required locale configuration", () => {
    expect(() => resolveFormattingLocale(undefined)).toThrow("A formatting locale is required");
    expect(() => resolveFormattingLocale("not_a_locale")).toThrow("Invalid formatting locale");
    expect(() => resolveFormattingLocale("ZZ")).toThrow("Invalid formatting locale");
  });

  it("resolves regions to authoritative formatting locales", () => {
    expect(resolveFormattingLocale("de-DE", "en")).toBe("de-DE");
    expect(resolveFormattingLocale("DE", "en")).toBe("de-DE");
    expect(resolveFormattingLocale("DE", "ja")).toBe("de-DE");
    expect(resolveFormattingLocale("TW", "en")).toBe("zh-TW");
    expect(resolveFormattingLocale("VN", "en")).toBe("vi-VN");
    expect(resolveFormattingLocale("VN", "vi")).toBe("vi-VN");
    expect(resolveFormattingLocale("AT", "en")).toBe("de-AT");
    expect(resolveFormattingLocale("RO", "en")).toBe("ro-RO");
    expect(resolveFormattingLocale("BG", "en")).toBe("bg-BG");
    expect(resolveFormattingLocale("en-US", "fr")).toBe("en-US");
  });

  it("preserves a language-only system locale", () => {
    const languages = vi.spyOn(window.navigator, "languages", "get").mockReturnValue(["en"]);

    try {
      const locale = resolveFormattingLocale("system");
      expect(locale).toBe("en");
      expect(resolveFormattingLocale(locale)).toBe("en");
    } finally {
      languages.mockRestore();
    }
  });

  it("skips reported system locales Intl cannot use", () => {
    const languages = vi
      .spyOn(window.navigator, "languages", "get")
      .mockReturnValue(["C", "POSIX", "de-DE"]);

    try {
      expect(resolveFormattingLocale("system")).toBe("de-DE");
    } finally {
      languages.mockRestore();
    }
  });

  it("falls back to a usable locale when WebKitGTK reports C for LC_ALL=C.UTF-8", () => {
    const languages = vi.spyOn(window.navigator, "languages", "get").mockReturnValue(["C"]);
    const language = vi.spyOn(window.navigator, "language", "get").mockReturnValue("C");

    try {
      const locale = resolveFormattingLocale("system");
      expect(Intl.NumberFormat.supportedLocalesOf(locale)).toEqual([locale]);
      expect(() => dateFnsLocaleFor(locale)).not.toThrow();
      expect(createFormatter("system", "UTC").formatDecimal(1234.5)).toBe(
        createFormatter(locale, "UTC").formatDecimal(1234.5),
      );
    } finally {
      languages.mockRestore();
      language.mockRestore();
    }
  });

  it("formats an English UI using the resolved Germany locale", () => {
    const formatter = createFormatter(resolveFormattingLocale("DE", "en"));
    expect(formatter.formatDecimal(1234.56)).toBe("1.234,56");
  });

  it.each(["en", "ja", "ko", "zh"])(
    "keeps German conventions authoritative with a %s UI",
    (uiLocale) => {
      const locale = resolveFormattingLocale("DE", uiLocale);
      const formatter = createFormatter(locale, "UTC");
      expect(locale).toBe("de-DE");
      expect(formatter.formatDecimal(1234.56)).toBe("1.234,56");
      expect(formatter.formatAmount(1234.56, "EUR")).toMatch(/^1\.234,56\s*€/);
      expect(formatter.formatPercent(0.125, { digits: 1 })).toMatch(/^12,5\s*%$/);
    },
  );

  it("combines date-fns UI language with regional week conventions", () => {
    const locale = dateFnsLocaleFor("en-DE");
    expect(locale.localize.month(0)).toBe("January");
    expect(locale.options?.weekStartsOn).toBe(1);
    expect(dateFnsLocaleFor("zh-HK").options?.weekStartsOn).toBe(0);
    expect(dateFnsLocaleFor("es-MX").localize.month(0)).toBe("enero");
    expect(dateFnsLocaleFor("es-MX").options?.weekStartsOn).toBe(0);
    expect(() => dateFnsLocaleFor(undefined)).toThrow("A resolved formatting locale is required");
  });

  it.each(["zh-TW", "zh-Hant", "zh-Hant-TW", "zh-HK", "zh-MO"])(
    "gives %s Traditional calendar text with a Sunday week start",
    (tag) => {
      const locale = dateFnsLocaleFor(tag);
      // Text comes from date-fns zhTW ...
      expect(locale.formatDistance).toBe(zhTW.formatDistance);
      expect(format(new Date(2026, 7, 30), "PPPP", { locale })).toContain("星期日");
      // ... but the week start comes from CLDR, which says Sunday for all of these.
      // date-fns ships zhTW with Monday, so returning it verbatim would be wrong.
      expect(locale.options?.weekStartsOn).toBe(0);
    },
  );

  it.each(["it-IT", "pt-BR", "nl-NL", "ar-EG", "fa-IR"])(
    "supports the arbitrary system locale %s in date-fns calendars",
    (locale) => {
      const dateFnsLocale = dateFnsLocaleFor(locale);
      const expectedMonth = new Intl.DateTimeFormat(locale, {
        calendar: "gregory",
        month: "long",
        timeZone: "UTC",
      }).format(new Date(Date.UTC(2020, 0, 1)));

      expect(dateFnsLocale.localize.month(0)).toBe(expectedMonth);
    },
  );

  it("parses locale-specific grouping and decimal separators", () => {
    expect(parseLocalizedNumber("$1,234.56", "en-US")).toBe(1234.56);
    expect(parseLocalizedNumber("$1,234.56", "fr-FR")).toBe(1234.56);
    expect(parseLocalizedNumber("1.234,56 €", "de-DE")).toBe(1234.56);
    expect(parseLocalizedNumber("1234.56", "de-DE")).toBe(1234.56);
    expect(parseLocalizedNumber("1,234.56", "de-DE")).toBe(1234.56);
    expect(parseLocalizedNumber("1.234", "de-DE")).toBe(1234);
    expect(parseLocalizedNumber("1\u202f234,56 $", "fr-CA")).toBe(1234.56);
    expect(parseLocalizedNumber("1,234", "en-US")).toBe(1234);
    expect(parseLocalizedNumber("1,234", "de-DE")).toBe(1.234);
    expect(parseLocalizedNumber("-$1,234.56", "en-US")).toBe(-1234.56);
    expect(parseLocalizedNumber(".5", "en-US")).toBe(0.5);
    expect(parseLocalizedNumber("1.", "en-US")).toBe(1);
    expect(parseLocalizedNumber("1\u202f234,56\u00a0$US", "fr-FR")).toBe(1234.56);
    expect(parseLocalizedNumber("元\u00a01,234.56", "ja-JP")).toBe(1234.56);
  });

  it("normalizes localized decimals as precision-preserving invariant strings", () => {
    expect(parseLocalizedDecimalString("123456789012345678,12345678", "de-DE")).toBe(
      "123456789012345678.12345678",
    );
    expect(parseLocalizedDecimalString("1234.56", "de-DE")).toBe("1234.56");
    expect(parseLocalizedDecimalString("١٬٢٣٤٫٥٦", "ar-EG")).toBe("1234.56");
    expect(parseLocalizedDecimalString("1,23", "en-US")).toBeUndefined();
  });

  it.each(["en-US", "en-IN", "de-CH"])(
    "rejects a leading zero group in %s instead of reading 0,125 as 125",
    (locale) => {
      for (const value of ["0,125", "00,125", "-0,125", "01,234", "0,125.5"]) {
        expect(parseLocalizedNumber(value, locale)).toBeUndefined();
        expect(parseLocalizedDecimalString(value, locale)).toBeUndefined();
      }
      expect(parseLocalizedNumber("0.125", locale)).toBe(0.125);
      expect(parseLocalizedNumber("1,234.5", locale)).toBe(1234.5);
      expect(parseLocalizedDecimalString("1,234.5", locale)).toBe("1234.5");
    },
  );

  it("keeps reading 0,125 as a decimal comma in de-DE", () => {
    expect(parseLocalizedNumber("0,125", "de-DE")).toBe(0.125);
    expect(parseLocalizedDecimalString("0,125", "de-DE")).toBe("0.125");
    expect(parseLocalizedNumber("001,234.56", "de-DE")).toBeUndefined();
  });

  it.each(["ar-EG", "fa-IR"])("checks Latin-digit grouping in the %s system locale", (locale) => {
    for (const value of ["0,125", "+0,125", "USD +0,125", "001,234.56", "+001,234.56"]) {
      expect(parseLocalizedNumber(value, locale)).toBeUndefined();
      expect(parseLocalizedDecimalString(value, locale)).toBeUndefined();
    }
    for (const value of ["1,234.56", "+1,234.56"]) {
      expect(parseLocalizedNumber(value, locale)).toBe(1234.56);
      expect(parseLocalizedDecimalString(value, locale)).toBe("1234.56");
    }
    expect(parseLocalizedNumber("+0.125", locale)).toBe(0.125);
    expect(parseLocalizedDecimalString("+0.125", locale)).toBe("0.125");
    expect(parseLocalizedNumber("+.5", locale)).toBe(0.5);
    expect(parseLocalizedDecimalString("+.5", locale)).toBe(".5");
    const native = new Intl.NumberFormat(locale).format(1234.56);
    expect(parseLocalizedNumber(native, locale)).toBe(1234.56);
    expect(parseLocalizedDecimalString(native, locale)).toBe("1234.56");
  });

  it.each(["de-DE", "de-AT", "fr-FR"])(
    "keeps the keyboard's decimal mark exact for Arabic digits in %s",
    (locale) => {
      expect(parseLocalizedNumber("٠,١٢٥", locale)).toBe(0.125);
      expect(parseLocalizedDecimalString("٠,١٢٥", locale)).toBe("0.125");
      expect(parseLocalizedNumber("١,٥", locale)).toBe(1.5);
      expect(parseLocalizedDecimalString("١,٥", locale)).toBe("1.5");
    },
  );

  it("keeps Arabic-digit grouping in Latin-digit locales", () => {
    expect(parseLocalizedNumber("€ ١.٢٣٤,٥٦", "de-DE")).toBe(1234.56);
    expect(parseLocalizedDecimalString("€ ١.٢٣٤,٥٦", "de-DE")).toBe("1234.56");
    expect(parseLocalizedNumber("١,٢٣٤.٥٦", "en-US")).toBeUndefined();
    expect(parseLocalizedDecimalString("١,٢٣٤.٥٦", "en-US")).toBeUndefined();
    for (const locale of ["en-US", "fa-IR"]) {
      for (const value of ["+.٥", "+.١٢٥"]) {
        expect(parseLocalizedNumber(value, locale)).toBeUndefined();
        expect(parseLocalizedDecimalString(value, locale)).toBeUndefined();
      }
    }
  });

  it.each([
    ["fr-FR", "USD"],
    ["fr-FR", "CAD"],
    ["ja-JP", "CNY"],
    ["zh-CN", "JPY"],
    ["ko-KR", "CNY"],
    ["pl-PL", "PLN"],
    ["sv-SE", "SEK"],
    ["da-DK", "DKK"],
    ["nb-NO", "NOK"],
    ["ar-EG", "EGP"],
    ["en-GB", "GBp"],
  ])("parses its own %s %s currency output", (locale, currency) => {
    const formatter = createFormatter(locale);
    expect(formatter.parseNumber(formatter.formatAmount(1234, currency))).toBe(1234);
  });

  it("parses system locales with non-Western grouping and digits", () => {
    expect(parseLocalizedNumber("12,34,567.89", "en-IN")).toBe(1234567.89);
    expect(parseLocalizedNumber("١٬٢٣٤٬٥٦٧٫٨٩", "ar-EG")).toBe(1234567.89);
  });

  it.each(["ja-JP", "ko-KR", "zh-CN"])("normalizes full-width numeric input for %s", (locale) => {
    expect(parseLocalizedNumber("１，２３４．５６", locale)).toBe(1234.56);
    expect(createFormatter(locale).parseNumber("１，２３４．５６")).toBe(1234.56);
  });

  it("rejects malformed mixed separators", () => {
    expect(parseLocalizedNumber("1,234.5.6", "en-US")).toBeUndefined();
    expect(parseLocalizedNumber("1,23", "en-US")).toBeUndefined();
    expect(parseLocalizedNumber("1.234,56", "en-US")).toBeUndefined();
    expect(parseLocalizedNumber("abc123", "en-US")).toBeUndefined();
  });

  it("parses ISO before the selected locale date order", () => {
    expect(parseLocalizedDate("2026-07-10", "en-US")?.getDate()).toBe(10);
    expect(parseLocalizedDate("2026/08/18", "en-US")).toEqual(new Date(2026, 7, 18));
    expect(parseLocalizedDate("07/10/2026", "en-US")?.getMonth()).toBe(6);
    expect(parseLocalizedDate("10/07/2026", "en-GB")?.getMonth()).toBe(6);
    expect(parseLocalizedDate("2026-07-10T00:00:00.000Z", "en-US")?.toISOString()).toBe(
      "2026-07-10T00:00:00.000Z",
    );
  });

  it.each(["fa-IR", "th-TH"])(
    "keeps ISO date-only values Gregorian for the %s calendar",
    (locale) => {
      expect(parseLocalizedDate("2026-08-18", locale)).toEqual(new Date(2026, 7, 18));
    },
  );

  it("preserves month-name and RFC date paste formats", () => {
    expect(parseLocalizedDate("3-Jan-2023", "en-US")?.getDate()).toBe(3);
    expect(parseLocalizedDate("August 18, 2026", "en-US")?.getMonth()).toBe(7);
    expect(parseLocalizedDate("Tue, 18 Aug 2026 00:00:00 GMT", "en-US")?.toISOString()).toBe(
      "2026-08-18T00:00:00.000Z",
    );
  });

  it.each([
    ["Jul 3, 2026", new Date(2026, 6, 3)],
    ["Jan 5, 2026", new Date(2026, 0, 5)],
    ["Nov 9, 2026", new Date(2026, 10, 9)],
    ["Jul 15, 2026", new Date(2026, 6, 15)],
  ])("does not confuse the day with a Japanese month in %s", (value, expected) => {
    expect(parseLocalizedDate(value, "ja-JP")).toEqual(expected);
  });

  it("parses localized month names and CJK full-width calendar dates", () => {
    const spanish = createFormatter("es-ES");
    const rendered = spanish.formatDate(new Date(2023, 0, 3));
    expect(rendered).toBe("3 ene 2023");
    expect(spanish.parseDate(rendered)?.getMonth()).toBe(0);
    expect(spanish.parseDate(rendered)?.getDate()).toBe(3);
    expect(parseLocalizedDate("２０２６/８/１８", "ja-JP")?.getFullYear()).toBe(2026);
    expect(parseLocalizedDate("２０２６/８/１８", "ja-JP")?.getMonth()).toBe(7);
    expect(parseLocalizedDate("２０２６/８/１８", "ja-JP")?.getDate()).toBe(18);
  });

  it.each(["ar-EG", "fa-IR", "th-TH"])(
    "round-trips native digits and calendars for %s",
    (locale) => {
      const formatter = createFormatter(locale);
      const rendered = formatter.formatCalendarDate("2026-08-18", {
        year: "numeric",
        month: "numeric",
        day: "numeric",
      });
      const parsed = formatter.parseDate(rendered);

      expect(parsed?.getFullYear()).toBe(2026);
      expect(parsed?.getMonth()).toBe(7);
      expect(parsed?.getDate()).toBe(18);

      const mediumParsed = formatter.parseDate(formatter.formatCalendarDate("2026-08-18"));
      expect(mediumParsed?.getFullYear()).toBe(2026);
      expect(mediumParsed?.getMonth()).toBe(7);
      expect(mediumParsed?.getDate()).toBe(18);
    },
  );

  it("interprets wall-clock datetimes in the configured timezone", () => {
    expect(parseDateTimeInTimezone("2026-08-18 09:00", "Asia/Tokyo")?.toISOString()).toBe(
      "2026-08-18T00:00:00.000Z",
    );
    expect(parseDateTimeInTimezone("2026-08-18T09:00:00-04:00", "Asia/Tokyo")?.toISOString()).toBe(
      "2026-08-18T13:00:00.000Z",
    );
  });

  it("preserves the published standalone formatter exports", () => {
    expect(formatAmount(1234.56, "USD")).toBe("$1,234.56");
    expect(formatPrice(1.2345, "USD")).toBe("$1.2345");
    expect(formatCompactAmount(1_250_000, "USD")).toBe("$1.25M");
    expect(formatPercent(0.125)).toBe("12.50%");
    expect(formatQuantity(1234.5)).toBe("1,234.5");
    expect(formatCurrencySymbol("USD")).toBe("$");
    expect(formatCurrencySymbol("CAD")).toBe("$");
    expect(formatCurrencySymbol("CNY")).toBe("¥");
    expect(formatAmount(1234.4, "JPY")).toBe("¥1,234.40");
    expect(formatAmount(1234.4, "KWD")).toBe("KWD 1,234.40");
  });

  it("does not apply the configured timezone to calendar dates", () => {
    const formatter = createFormatter("en-CA", "Pacific/Honolulu");
    expect(
      formatter.formatCalendarDate("2026-07-10", {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
      }),
    ).toBe("2026-07-10");
  });

  it.each(["ja-JP", "ko-KR", "zh-CN"])(
    "uses the locale's native calendar range pattern for %s",
    (locale) => {
      const options: Intl.DateTimeFormatOptions = {
        month: "short",
        day: "numeric",
        timeZone: "UTC",
      };
      const expected = new Intl.DateTimeFormat(locale, options).formatRange(
        new Date(Date.UTC(2026, 6, 1)),
        new Date(Date.UTC(2026, 6, 3)),
      );
      expect(
        createFormatter(locale).formatCalendarDateRange("2026-07-01", "2026-07-03", options),
      ).toBe(expected);
    },
  );

  it("formats the same values according to locale", () => {
    const us = createFormatter("en-US");
    const de = createFormatter("de-DE");
    expect(us.formatDecimal(1234.56)).toBe("1,234.56");
    expect(de.formatDecimal(1234.56)).toBe("1.234,56");
    expect(us.formatDate(new Date(2026, 6, 10), { dateStyle: "short" })).not.toBe(
      de.formatDate(new Date(2026, 6, 10), { dateStyle: "short" }),
    );
  });

  it("preserves currency placement, grouping, signs, compact values, percentages, and quantities", () => {
    const us = createFormatter("en-US");
    const de = createFormatter("de-DE");
    const fr = createFormatter("fr-FR");

    expect(us.formatAmount(-1234.56, "USD")).toBe("-$1,234.56");
    expect(de.formatAmount(1234.56, "EUR")).toMatch(/^1\.234,56\s*€/);
    expect(fr.formatAmount(1234.56, "EUR")).toMatch(/^1[\u00a0\u202f ]234,56\s*€/);
    expect(us.formatCompactAmount(1_250_000, "USD")).toBe("$1.25M");
    expect(fr.formatCompactAmount(1_250_000, "EUR")).toMatch(/^1,25\s*M\s*€/);
    const ca = createFormatter("en-CA");
    expect(ca.formatCompactAmount(47_000, "USD")).toBe("US$47K");
    expect(ca.formatCompactAmount(47_000, "USD", true, "narrowSymbol")).toBe("$47K");
    expect(us.formatPercent(-0.125)).toBe("-12.50%");
    expect(fr.formatPercent(0.125)).toMatch(/^12,50[\u00a0\u202f ]%$/);
    expect(us.formatQuantity(1234.56789)).toBe("1,234.56789");
    expect(fr.formatQuantity(1234.56789)).toMatch(/^1[\u00a0\u202f ]234,56789$/);
    expect(us.formatRoundedAmount(1234.56, "GBp")).toBe("1,235p");
    expect(us.formatPercent(0, { signDisplay: "exceptZero" })).toBe("0.00%");
  });

  it("uses each currency's standard minor units for amounts", () => {
    const ja = createFormatter("ja-JP");
    const ko = createFormatter("ko-KR");
    const en = createFormatter("en-US");

    expect(ja.formatAmount(1234.4, "JPY")).toBe(
      new Intl.NumberFormat("ja-JP", { style: "currency", currency: "JPY" }).format(1234.4),
    );
    expect(ko.formatAmount(1234.4, "KRW")).toBe(
      new Intl.NumberFormat("ko-KR", { style: "currency", currency: "KRW" }).format(1234.4),
    );
    expect(en.formatAmount(1.2345, "KWD")).toBe(
      new Intl.NumberFormat("en-US", { style: "currency", currency: "KWD" }).format(1.2345),
    );
    expect(ja.formatAmount(1234.4, "JPY", false)).toBe("1,234");
    expect(en.formatAmount(1.2345, "KWD", false)).toBe("1.235");
    expect(ja.formatAmount(-0.4, "JPY")).not.toContain("-");
  });

  it("keeps formatter instances isolated and converts timestamps by timezone", () => {
    const losAngeles = createFormatter("en-US", "America/Los_Angeles");
    const tokyo = createFormatter("en-US", "Asia/Tokyo");
    const instant = "2026-07-10T01:30:00.000Z";
    const options: Intl.DateTimeFormatOptions = {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    };

    expect(losAngeles.formatDateTime(instant, options)).toBe("07/09/2026, 18:30");
    expect(tokyo.formatDateTime(instant, options)).toBe("07/10/2026, 10:30");
    expect(losAngeles.formatDecimal(1234.5)).toBe("1,234.5");
    expect(createFormatter("fr-FR").formatDecimal(1234.5)).toMatch(/^1[\u00a0\u202f ]234,5$/);
    expect(losAngeles.formatDecimal(1234.5)).toBe("1,234.5");
  });

  it("honors an explicit per-call timezone over the configured timezone", () => {
    const formatter = createFormatter("en-US", "America/Los_Angeles");
    expect(
      formatter.formatDate("2026-07-10T00:00:00.000Z", {
        year: "numeric",
        month: "short",
        day: "numeric",
        timeZone: "UTC",
      }),
    ).toBe("Jul 10, 2026");
  });

  it("injects one formatter into pure formatting helpers", () => {
    const formatting = createFormatter("de-DE");
    expect(formatting.formatAmount(1234.56, "EUR")).toMatch(/1\.234,56/);
    expect(formatting.formatPercent(0.125)).toBe("12,50 %");
    expect(
      formatOptionSubtitle(
        {
          underlying: "AAPL",
          expiration: "2026-07-23",
          strikePrice: 1234.5,
          optionType: "CALL",
        },
        "USD",
        formatting,
      ),
    ).toContain("1.234,50\u00a0$");
  });
});

describe("pt-BR calendar text", () => {
  it("uses Brazilian month names, ordinals and a 24-hour clock", () => {
    const locale = dateFnsLocaleFor(resolveFormattingLocale("BR"));
    const date = new Date(2026, 2, 9, 15, 30);

    // Without a real ptBR entry the generic fallback keeps en-US ordinals,
    // quarters and a 12-hour clock behind Portuguese month names.
    expect(format(date, "p", { locale })).toBe("15:30");
    expect(format(date, "PPPP", { locale })).toBe("segunda-feira, 9 de março de 2026");
    expect(format(date, "QQQQ", { locale })).toBe("1º trimestre");
  });
});

describe("pt-PT formatting", () => {
  it("keeps Portugal on European conventions, not Brazilian ones", () => {
    const brazil = resolveFormattingLocale("BR");
    const portugal = resolveFormattingLocale("PT");
    expect(brazil).toBe("pt-BR");
    expect(portugal).toBe("pt-PT");

    // The two variants put the currency symbol on opposite sides (the space
    // between symbol and digits is a non-breaking one, so match on position).
    expect(createFormatter(brazil).formatAmount(1234.56, "EUR")).toMatch(/^\u20ac\s?1\.234,56$/);
    expect(createFormatter(portugal).formatAmount(1234.56, "EUR")).toMatch(/^1\s?234,56\s?\u20ac$/);
  });

  it("uses European Portuguese calendar data", () => {
    const locale = dateFnsLocaleFor(resolveFormattingLocale("PT"));
    const date = new Date(2026, 2, 9, 15, 30);

    expect(locale.code).toBe("pt");
    expect(format(date, "p", { locale })).toBe("15:30");
    expect(format(date, "PPPP", { locale })).toBe("segunda-feira, 9 de março de 2026");
  });
});

describe("de-CH formatting", () => {
  // Switzerland keeps German calendar text but neither German nor French
  // separators: digits group with an apostrophe and the decimal mark is a dot.
  const swissDecimal = /^1['’]234\.56$/;

  it("resolves Switzerland to Swiss German, not Germany", () => {
    expect(resolveFormattingLocale("CH")).toBe("de-CH");
    expect(resolveFormattingLocale("de-CH")).toBe("de-CH");
  });

  it("groups with an apostrophe and marks decimals with a dot", () => {
    const formatter = createFormatter(resolveFormattingLocale("CH"), "UTC");

    expect(formatter.formatDecimal(1234.56)).toMatch(swissDecimal);
    expect(formatter.formatAmount(1234.56, "CHF")).toMatch(
      /^CHF\s?1['’]234\.56$|^1['’]234\.56\s?CHF$/,
    );
    expect(formatter.formatPercent(0.125, { digits: 1 })).toMatch(/^12\.5\s*%$/);
    // Germany shares the language and differs on both separators.
    expect(createFormatter("de-DE", "UTC").formatDecimal(1234.56)).toBe("1.234,56");
  });

  it("writes dates day-first with dot separators", () => {
    const formatter = createFormatter(resolveFormattingLocale("CH"), "UTC");
    const date = new Date(Date.UTC(2026, 6, 10, 14, 30));

    expect(formatter.formatDate(date, { dateStyle: "short" })).toMatch(/^10\.07\.(?:20)?26$/);
    expect(formatter.formatTime(date, { timeStyle: "short" })).toBe("14:30");
    expect(parseLocalizedDate("10.07.2026", "de-CH")).toEqual(new Date(2026, 6, 10));
  });

  it("round-trips Swiss numbers through parsing", () => {
    const formatter = createFormatter(resolveFormattingLocale("CH"), "UTC");
    const grouped = formatter.formatDecimal(1234.56);

    expect(parseLocalizedNumber(grouped, "de-CH")).toBe(1234.56);
    expect(parseLocalizedNumber("1234.56", "de-CH")).toBe(1234.56);
    expect(parseLocalizedDecimalString(grouped, "de-CH")).toBe("1234.56");
  });

  it("accepts either apostrophe as the Swiss group separator", () => {
    // Engines disagree on ' and ’, and text copied from elsewhere may use the other one.
    for (const grouped of ["1'234.56", "1’234.56"]) {
      expect(parseLocalizedNumber(grouped, "de-CH")).toBe(1234.56);
      expect(parseLocalizedDecimalString(grouped, "de-CH")).toBe("1234.56");
    }
    expect(parseLocalizedNumber("1’23.5", "de-CH")).toBeUndefined();
    expect(parseLocalizedNumber("1’234.56", "en-US")).toBeUndefined();
  });

  it("uses German calendar text with a Monday week start", () => {
    const locale = dateFnsLocaleFor(resolveFormattingLocale("CH"));

    expect(locale.localize.month(0)).toBe("Januar");
    expect(locale.options?.weekStartsOn).toBe(1);
  });
});

describe("de-AT formatting", () => {
  const locale = resolveFormattingLocale("AT");
  const formatter = createFormatter(locale);

  it.each([
    ["EUR", 1234.56, "1234.56"],
    ["USD", 1234.56, "1234.56"],
    ["CAD", 1234.56, "1234.56"],
    ["EUR", -1234567.89, "-1234567.89"],
    ["JPY", 1234, "1234"],
  ] as const)("round-trips Austrian %s currency amounts (%s)", (currency, value, expected) => {
    const amount = formatter.formatAmount(value, currency);

    expect(formatter.parseNumber(amount)).toBe(value);
    expect(parseLocalizedNumber(amount, locale)).toBe(value);
    expect(parseLocalizedDecimalString(amount, locale)).toBe(expected);
  });

  it("accepts decimal and currency grouping while preserving precision", () => {
    expect(formatter.parseNumber(formatter.formatDecimal(1234.56))).toBe(1234.56);
    expect(parseLocalizedDecimalString("1.234,56", locale)).toBe("1234.56");
    expect(parseLocalizedDecimalString("€ 123.456.789.012.345.678,12345678", locale)).toBe(
      "123456789012345678.12345678",
    );
  });

  it("uses a currency affix to disambiguate whole amounts", () => {
    expect(formatter.parseNumber("€ 1.234")).toBe(1234);
    expect(parseLocalizedDecimalString("€ 1.234", locale)).toBe("1234");
    expect(formatter.parseNumber("1.234")).toBe(1.234);
    expect(parseLocalizedDecimalString("1.234", locale)).toBe("1.234");
  });

  it.each(["1234.56", "1,234.56", "$1,234.56"])("preserves machine-formatted input %s", (value) => {
    expect(formatter.parseNumber(value)).toBe(1234.56);
    expect(parseLocalizedDecimalString(value, locale)).toBe("1234.56");
  });

  it.each(["12.34,56", "1.23.456,78", "1.234,5.6", "1.234,56,78"])(
    "rejects malformed Austrian currency grouping %s",
    (value) => {
      expect(formatter.parseNumber(`€ ${value}`)).toBeUndefined();
      expect(parseLocalizedDecimalString(`€ ${value}`, locale)).toBeUndefined();
    },
  );
});

describe("vi-VN formatting", () => {
  const locale = resolveFormattingLocale("VN");
  const formatter = createFormatter(locale);

  it("resolves Vietnam region to Vietnamese formatting locale", () => {
    expect(locale).toBe("vi-VN");
    expect(resolveFormattingLocale("VN", "en")).toBe("vi-VN");
    expect(resolveFormattingLocale("VN", "vi")).toBe("vi-VN");
    expect(resolveFormattingLocale("vi-VN")).toBe("vi-VN");
  });

  it.each([
    ["VND", 1234567, "1234567"],
    ["USD", 1234.56, "1234.56"],
    ["EUR", 1234.56, "1234.56"],
    ["VND", -1234567, "-1234567"],
  ] as const)("round-trips Vietnamese %s currency amounts (%s)", (currency, value, expected) => {
    const amount = formatter.formatAmount(value, currency);

    expect(formatter.parseNumber(amount)).toBe(value);
    expect(parseLocalizedNumber(amount, locale)).toBe(value);
    expect(parseLocalizedDecimalString(amount, locale)).toBe(expected);
  });

  it("accepts decimal and currency grouping while preserving precision", () => {
    expect(formatter.parseNumber(formatter.formatDecimal(1234.56))).toBe(1234.56);
    expect(parseLocalizedDecimalString("1.234,56", locale)).toBe("1234.56");
    expect(parseLocalizedDecimalString("123.456.789.012.345.678,12345678 ₫", locale)).toBe(
      "123456789012345678.12345678",
    );
  });

  it("parses grouped integers and localized decimals", () => {
    expect(formatter.parseNumber("1.234 ₫")).toBe(1234);
    expect(parseLocalizedDecimalString("1.234 ₫", locale)).toBe("1234");
    expect(formatter.parseNumber("1.234")).toBe(1234);
    expect(parseLocalizedDecimalString("1.234", locale)).toBe("1234");
    expect(formatter.parseNumber("1,234")).toBe(1.234);
    expect(parseLocalizedDecimalString("1,234", locale)).toBe("1.234");
  });

  it.each(["1234.56", "1,234.56", "$1,234.56"])("preserves machine-formatted input %s", (value) => {
    expect(formatter.parseNumber(value)).toBe(1234.56);
    expect(parseLocalizedDecimalString(value, locale)).toBe("1234.56");
  });

  it.each(["12.34,56", "1.23.456,78", "1.234,5.6", "1.234,56,78"])(
    "rejects malformed Vietnamese currency grouping %s",
    (value) => {
      expect(formatter.parseNumber(`${value} ₫`)).toBeUndefined();
      expect(parseLocalizedDecimalString(`${value} ₫`, locale)).toBeUndefined();
    },
  );

  it("formats dates and configures date-fns locale with Monday week start", () => {
    const dateFnsLocale = dateFnsLocaleFor("vi-VN");
    expect(dateFnsLocale.options?.weekStartsOn).toBe(1);
    expect(dateFnsLocale.localize.month(0)).toMatch(/tháng một/i);
    expect(parseLocalizedDate("10/07/2026", "vi-VN")?.getMonth()).toBe(6);
  });
});

describe("en-IN formatting", () => {
  it("resolves India to Indian English", () => {
    expect(resolveFormattingLocale("IN")).toBe("en-IN");
    expect(resolveFormattingLocale("en-IN")).toBe("en-IN");
  });

  it("groups in lakhs and crores", () => {
    const formatter = createFormatter(resolveFormattingLocale("IN"), "UTC");

    expect(formatter.formatDecimal(1234567.89)).toBe("12,34,567.89");
    expect(formatter.formatAmount(1234567.89, "INR")).toBe("₹12,34,567.89");
    expect(formatter.formatCompactAmount(1234567.89, "INR")).toBe("₹12.35L");
    expect(formatter.formatCompactAmount(12345678, "INR")).toBe("₹1.23Cr");
    expect(formatter.formatPercent(0.125, { digits: 1 })).toBe("12.5%");
    // The United States shares the language and groups in thousands.
    expect(createFormatter("en-US", "UTC").formatDecimal(1234567.89)).toBe("1,234,567.89");
  });

  it("writes dates day-first and round-trips Indian grouping", () => {
    const formatter = createFormatter(resolveFormattingLocale("IN"), "UTC");
    const date = new Date(Date.UTC(2026, 6, 10, 14, 30));

    expect(formatter.formatDate(date, { dateStyle: "short" })).toBe("10/07/26");
    expect(parseLocalizedDate("10/07/2026", "en-IN")).toEqual(new Date(2026, 6, 10));
    expect(formatter.parseNumber(formatter.formatDecimal(1234567.89))).toBe(1234567.89);
    expect(parseLocalizedDecimalString("12,34,567.89", "en-IN")).toBe("1234567.89");
  });

  it("uses English calendar text with a Sunday week start", () => {
    const locale = dateFnsLocaleFor(resolveFormattingLocale("IN"));

    expect(locale.localize.month(0)).toBe("January");
    expect(locale.options?.weekStartsOn).toBe(0);
  });
});

describe("per-currency formatting regions", () => {
  it("formats symbol-free amounts with the requested decimal precision", () => {
    const formatting = createAmountFormatting("US", undefined, { INR: "IN", JPY: "JP" });
    const fixedTwo = { minimumFractionDigits: 2, maximumFractionDigits: 2 };

    expect(formatting.formatDecimalAmount(1234567.89, "INR", fixedTwo)).toBe("12,34,567.89");
    expect(formatting.formatDecimalAmount(1234567.89, "USD", fixedTwo)).toBe("1,234,567.89");
    // Precision belongs to the display, even for currencies with other minor units.
    expect(formatting.formatDecimalAmount(1234.5, "JPY", fixedTwo)).toBe("1,234.50");
    expect(formatting.formatDecimalAmount(1234.5, "BHD", fixedTwo)).toBe("1,234.50");
    expect(formatting.formatDecimalAmount(-1234567.89, "INR", { maximumFractionDigits: 0 })).toBe(
      "-12,34,568",
    );
    expect(formatting.formatDecimalAmount(1234567.8912, "INR")).toBe("12,34,567.891");
    expect(formatting.formatDecimalAmount("2500", "USD")).toBe("2,500");
    expect(formatting.formatDecimalAmount(1234.5, "GBp")).toBe("1,234.5");
  });

  it("shares cached decimal formatters across currencies in the same region", () => {
    const formatting = createAmountFormatting("US", undefined, { INR: "IN", NPR: "IN" });
    const OriginalNumberFormat = Intl.NumberFormat;
    const constructor = vi.spyOn(Intl, "NumberFormat").mockImplementation(function (...args) {
      return new OriginalNumberFormat(...args);
    });
    try {
      formatting.formatDecimalAmount(1234.5, "INR");
      formatting.formatDecimalAmount(1234.5, "INR", {
        minimumFractionDigits: 2,
        maximumFractionDigits: 2,
      });
      formatting.formatDecimalAmount(1234.5, "INR", { maximumFractionDigits: 0 });
      expect(constructor).not.toHaveBeenCalled();

      formatting.formatDecimalAmount(1234.5, "INR", {
        minimumFractionDigits: 1,
        maximumFractionDigits: 4,
      });
      formatting.formatDecimalAmount(1234.5, "NPR", {
        maximumFractionDigits: 4,
        minimumFractionDigits: 1,
      });
      expect(constructor).toHaveBeenCalledTimes(1);
    } finally {
      constructor.mockRestore();
    }
  });

  it("formats each overridden currency in its own region", () => {
    const formatting = createAmountFormatting("US", undefined, { INR: "IN" });

    expect(formatting.formatAmount(1234567.89, "INR")).toBe("₹12,34,567.89");
    expect(formatting.formatAmount(1234567.89, "USD")).toBe("$1,234,567.89");
    expect(formatting.formatCompactAmount(123456789, "INR")).toBe("₹12.35Cr");
    expect(formatting.formatCompactAmount(123456789, "USD")).toBe("$123.46M");
    expect(formatting.formatRoundedAmount(1234567.89, "INR")).toBe("₹12,34,568");
    expect(formatting.formatPrice(1234567.5, "INR")).toBe("₹12,34,567.50");
    expect(formatting.formatAmount(1234567.89, "INR", false)).toBe("12,34,567.89");
    expect(formatting.currencyLocale("inr")).toBe("en-IN");
    expect(formatting.currencyLocale("USD")).toBe("en-US");
  });

  it("keeps US grouping for USD when the global region is India", () => {
    const formatting = createAmountFormatting("IN", undefined, { USD: "US" });

    expect(formatting.formatAmount(1234567.89, "INR")).toBe("₹12,34,567.89");
    expect(formatting.formatAmount(1234567.89, "USD")).toBe("$1,234,567.89");
    expect(formatting.formatCompactAmount(1234567.89, "USD")).toBe("$1.23M");
  });

  it("formats quote units in the region of their major currency", () => {
    const formatting = createAmountFormatting("US", undefined, { GBP: "DE" });

    expect(formatting.formatAmount(1234.5, "GBp")).toBe("1.234,50p");
    expect(formatting.currencyLocale("GBX")).toBe("de-DE");
  });

  it("matches the global formatter when there are no overrides", () => {
    const global = createAmountFormatting("DE");

    for (const formatting of [
      createAmountFormatting("DE", undefined, {}),
      createAmountFormatting("DE", undefined, { INR: "IN" }),
    ]) {
      expect(formatting.formatAmount(1234567.89, "EUR")).toBe(
        global.formatAmount(1234567.89, "EUR"),
      );
      expect(formatting.formatCompactAmount(1234567.89, "USD")).toBe(
        global.formatCompactAmount(1234567.89, "USD"),
      );
      expect(formatting.formatCurrencySymbol("USD")).toBe(global.formatCurrencySymbol("USD"));
      expect(formatting.formatDecimalAmount(1234567.89, "EUR")).toBe(
        global.formatDecimalAmount(1234567.89, "EUR"),
      );
      expect(formatting.currencyLocale("EUR")).toBe("de-DE");
    }
  });
});
