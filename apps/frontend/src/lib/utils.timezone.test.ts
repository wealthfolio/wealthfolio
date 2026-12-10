import { afterEach, describe, expect, it, vi } from "vitest";

import { createFormatter } from "@wealthfolio/ui";
import {
  currentMinute,
  formatDate,
  formatDateISO,
  formatDateTime,
  formatDistanceToNow,
  resolveDisplayTimezone,
} from "./utils";

const formatting = createFormatter("en-US", "UTC");

describe("timezone formatting", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("formats with configured timezone", () => {
    const instant = "2025-01-01T00:30:00Z";
    const timezone = "America/Los_Angeles";

    const expectedDate = new Intl.DateTimeFormat("en-US", {
      year: "numeric",
      month: "short",
      day: "numeric",
      timeZone: timezone,
    }).format(new Date(instant));
    const expectedTime = new Intl.DateTimeFormat("en-US", {
      hour: "numeric",
      minute: "numeric",
      second: "numeric",
      timeZone: timezone,
    }).format(new Date(instant));

    const formatted = formatDateTime(instant, formatting, timezone);
    expect(formatted.date).toBe(expectedDate);
    expect(formatted.time).toBe(expectedTime);
  });

  it("falls back to browser timezone for invalid configured timezone", () => {
    const instant = "2025-01-01T00:30:00Z";
    const fallbackTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone;

    expect(resolveDisplayTimezone("Mars/Phobos")).toBe(fallbackTimezone);

    const expectedDate = new Intl.DateTimeFormat("en-US", {
      year: "numeric",
      month: "short",
      day: "numeric",
      timeZone: fallbackTimezone,
    }).format(new Date(instant));

    const formatted = formatDateTime(instant, formatting, "Mars/Phobos");
    expect(formatted.date).toBe(expectedDate);
  });

  it("keeps resolving a timezone the same way when asked again", () => {
    const fallbackTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone;

    for (let attempt = 0; attempt < 2; attempt++) {
      expect(resolveDisplayTimezone(" Asia/Tokyo ")).toBe("Asia/Tokyo");
      expect(resolveDisplayTimezone("Mars/Phobos")).toBe(fallbackTimezone);
      expect(resolveDisplayTimezone("")).toBe(fallbackTimezone);
    }
  });

  it("writes out the weekday and leaves seconds out when asked", () => {
    const instant = "2025-01-01T00:30:15Z";
    const timezone = "America/Los_Angeles";

    const plain = formatDateTime(instant, formatting, timezone);
    const heading = formatDateTime(instant, formatting, timezone, {
      weekday: "long",
      omitSeconds: true,
    });

    expect(plain.date).toBe("Dec 31, 2024");
    expect(plain.time).toBe("4:30:15 PM");
    expect(heading.date).toBe("Tuesday, Dec 31, 2024");
    expect(heading.time).toBe("4:30 PM");
  });

  it("formats date picker dates without UTC day shift", () => {
    const originalTimezone = process.env.TZ;
    process.env.TZ = "Europe/Helsinki";

    try {
      const selectedDate = new Date(2026, 4, 2);

      expect(selectedDate.toISOString().split("T")[0]).toBe("2026-05-01");
      expect(formatDateISO(selectedDate)).toBe("2026-05-02");
    } finally {
      process.env.TZ = originalTimezone;
    }
  });

  it("keeps date-only values on the same calendar day", () => {
    const configuredFormatting = createFormatter("en-US", "Pacific/Honolulu");

    expect(formatDate("2026-07-10", configuredFormatting)).toBe("Jul 10, 2026");
  });

  it("uses the UI language for relative prose, independently of date formatting", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-08-18T12:00:00Z"));

    expect(
      formatDistanceToNow(
        new Date("2026-08-16T12:00:00Z"),
        { locale: "fr-FR", uiLocale: "en" },
        { addSuffix: true },
      ),
    ).toBe("2 days ago");
  });
});

describe("currentMinute", () => {
  const originalTz = process.env.TZ;

  afterEach(() => {
    vi.useRealTimers();
    if (originalTz === undefined) {
      delete process.env.TZ;
    } else {
      process.env.TZ = originalTz;
    }
  });

  it("keeps the second pass of a repeated DST hour", () => {
    process.env.TZ = "America/New_York";
    // 01:35:42 EST, the second 01:35 on the night clocks fall back.
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-11-01T06:35:42.123Z"));

    expect(currentMinute().toISOString()).toBe("2026-11-01T06:35:00.000Z");
  });
});
