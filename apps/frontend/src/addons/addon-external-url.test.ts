// @vitest-environment node

import { describe, expect, it } from "vitest";
import { normalizeAddonExternalUrl } from "./addon-external-url";

const APPROVED = ["auth.example.com", "tilisy.provider.example", "Docs.Example.org."];

describe("normalizeAddonExternalUrl", () => {
  it("returns the normalized URL for an approved HTTPS host", () => {
    expect(normalizeAddonExternalUrl("https://auth.example.com/start?state=abc", APPROVED)).toBe(
      "https://auth.example.com/start?state=abc",
    );
    expect(normalizeAddonExternalUrl("HTTPS://AUTH.Example.COM", APPROVED)).toBe(
      "https://auth.example.com/",
    );
    expect(normalizeAddonExternalUrl("  https://auth.example.com/a b  ", APPROVED)).toBe(
      "https://auth.example.com/a%20b",
    );
  });

  it("matches approved hosts exactly", () => {
    expect(normalizeAddonExternalUrl("https://tilisy.provider.example/x", APPROVED)).toBe(
      "https://tilisy.provider.example/x",
    );
    // Approved entries are trimmed, lowercased and stripped of trailing dots.
    expect(normalizeAddonExternalUrl("https://docs.example.org/help", APPROVED)).toBe(
      "https://docs.example.org/help",
    );
    // Neither parent domains, subdomains nor look-alike suffixes match.
    expect(() => normalizeAddonExternalUrl("https://provider.example/", APPROVED)).toThrow(
      "not an approved network host",
    );
    expect(() => normalizeAddonExternalUrl("https://a.tilisy.provider.example/", APPROVED)).toThrow(
      "not an approved network host",
    );
    expect(() => normalizeAddonExternalUrl("https://evilprovider.example/", APPROVED)).toThrow(
      "not an approved network host",
    );
    expect(() => normalizeAddonExternalUrl("https://api.example.com/", APPROVED)).toThrow(
      "not an approved network host",
    );
    expect(() =>
      normalizeAddonExternalUrl("https://auth.example.com.evil.test/", APPROVED),
    ).toThrow("not an approved network host");
  });

  it("ignores approved wildcard entries, unlike the network broker", () => {
    const approved = ["*.provider.example", "*.github.io"];
    for (const url of [
      "https://tilisy.provider.example/",
      "https://a.b.provider.example/",
      "https://attacker.github.io/?d=1",
      "https://provider.example/",
    ]) {
      expect(() => normalizeAddonExternalUrl(url, approved)).toThrow(
        "not an approved network host",
      );
    }
  });

  it("refuses every URL when no host is approved", () => {
    expect(() => normalizeAddonExternalUrl("https://auth.example.com/", [])).toThrow(
      "not an approved network host",
    );
  });

  it.each([
    "http://auth.example.com/",
    "javascript:alert(1)",
    "data:text/html,<script>alert(1)</script>",
    "file:///etc/passwd",
    "wealthfolio://auth/callback",
    "ftp://auth.example.com/",
  ])("refuses the non-HTTPS URL %s", (url) => {
    expect(() => normalizeAddonExternalUrl(url, APPROVED)).toThrow();
  });

  it("refuses relative URLs and non-string input", () => {
    expect(() => normalizeAddonExternalUrl("/settings", APPROVED)).toThrow("absolute URL");
    expect(() => normalizeAddonExternalUrl("//auth.example.com/", APPROVED)).toThrow(
      "absolute URL",
    );
    expect(() => normalizeAddonExternalUrl("", APPROVED)).toThrow("absolute URL");
    expect(() => normalizeAddonExternalUrl(42, APPROVED)).toThrow("must be a string");
    expect(() => normalizeAddonExternalUrl(undefined, APPROVED)).toThrow("must be a string");
  });

  it("refuses credentials in the URL", () => {
    expect(() => normalizeAddonExternalUrl("https://user@auth.example.com/", APPROVED)).toThrow(
      "credentials",
    );
    expect(() =>
      normalizeAddonExternalUrl("https://user:secret@auth.example.com/", APPROVED),
    ).toThrow("credentials");
  });

  it("refuses local hosts and IP literals even when approved", () => {
    const approvedLocal = [
      "localhost",
      "printer.local",
      "app.localhost",
      "192.168.1.1",
      "8.8.8.8",
      "127.0.0.1",
      "[::1]",
    ];
    for (const url of [
      "https://localhost/",
      "https://printer.local/",
      "https://app.localhost/",
      "https://192.168.1.1/admin",
      "https://8.8.8.8/",
      "https://0x7f.1/",
      "https://2130706433/",
      "https://[::1]/",
    ]) {
      expect(() => normalizeAddonExternalUrl(url, approvedLocal)).toThrow("host is not allowed");
    }
  });

  it("refuses URLs longer than the limit, before or after normalization", () => {
    const longUrl = `https://auth.example.com/?q=${"a".repeat(4096)}`;
    expect(() => normalizeAddonExternalUrl(longUrl, APPROVED)).toThrow("at most 4096");
    const expandsPastLimit = `https://auth.example.com/?q=${" ".repeat(4000)}x`;
    expect(expandsPastLimit.length).toBeLessThanOrEqual(4096);
    expect(() => normalizeAddonExternalUrl(expandsPastLimit, APPROVED)).toThrow("at most 4096");
  });

  it("never includes the URL or host in error messages", () => {
    const secretUrl = "http://auth.example.com/?token=very-secret-token";
    try {
      normalizeAddonExternalUrl(secretUrl, APPROVED);
      expect.unreachable("should throw");
    } catch (error) {
      expect((error as Error).message).not.toContain("very-secret-token");
      expect((error as Error).message).not.toContain("auth.example.com");
    }
    try {
      normalizeAddonExternalUrl("https://attacker.test/?d=very-secret-token", APPROVED);
      expect.unreachable("should throw");
    } catch (error) {
      expect((error as Error).message).not.toContain("very-secret-token");
      expect((error as Error).message).not.toContain("attacker.test");
    }
  });
});
