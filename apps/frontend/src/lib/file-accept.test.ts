// @vitest-environment jsdom
import { renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { matchesAccept, useFilePickerAccept } from "./file-accept";

const platform = vi.hoisted(() => ({ isTauri: false, isAndroid: false }));
vi.mock("@/hooks/use-platform", () => ({ usePlatform: () => platform }));

const file = (name: string, type = "") => new File(["x"], name, { type });

describe("matchesAccept", () => {
  it("matches extensions in any case, whatever MIME type the file reports", () => {
    expect(matchesAccept(file("a.csv", "text/comma-separated-values"), ".csv")).toBe(true);
    expect(matchesAccept(file("a.CSV", "application/octet-stream"), ".csv")).toBe(true);
    expect(matchesAccept(file("a.pdf", "text/csv"), ".csv")).toBe(false);
    expect(matchesAccept(file("a.csv.pdf"), ".csv")).toBe(false);
  });

  it("matches MIME types, wildcards and spaced lists", () => {
    expect(matchesAccept(file("logo", "image/png"), "image/*")).toBe(true);
    expect(matchesAccept(file("data", "text/csv"), ".xlsx, text/csv")).toBe(true);
    expect(matchesAccept(file("a.xlsx"), ".csv, .xlsx")).toBe(true);
    expect(matchesAccept(file("a.txt", "text/plain"), ".csv, image/*")).toBe(false);
  });

  it("accepts any file when the list is empty", () => {
    expect(matchesAccept(file("a.bin"), "")).toBe(true);
  });
});

describe("useFilePickerAccept", () => {
  it.each([
    { runtime: "Android app", isTauri: true, isAndroid: true, expected: undefined },
    { runtime: "Android browser", isTauri: false, isAndroid: true, expected: ".csv" },
    { runtime: "iOS or desktop app", isTauri: true, isAndroid: false, expected: ".csv" },
    { runtime: "desktop browser", isTauri: false, isAndroid: false, expected: ".csv" },
  ])("gives the $runtime's picker $expected", ({ isTauri, isAndroid, expected }) => {
    Object.assign(platform, { isTauri, isAndroid });
    const { result } = renderHook(() => useFilePickerAccept(".csv"));
    expect(result.current).toBe(expected);
  });
});
