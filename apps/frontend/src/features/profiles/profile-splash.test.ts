import { runInNewContext } from "node:vm";
import html from "../../../index.html?raw";
import { afterEach, expect, it, vi } from "vitest";

const bootstrap = /<script>([\s\S]*?)<\/script>/.exec(html)![1];

afterEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  document.documentElement.classList.remove("profile-opening", "light", "dark");
  document.documentElement.style.colorScheme = "";
  vi.restoreAllMocks();
});

// The OS prefers dark.
const darkOs = { matchMedia: (query: string) => ({ matches: query.includes("dark") }) };

it.each([
  [null, "light"],
  ["light", "light"],
  ["dark", "dark"],
  ["system", "dark"],
])("paints the cached theme mode %s as %s before the app loads", (cached, resolved) => {
  if (cached !== null) localStorage.setItem("wealthfolio-theme", cached);
  runInNewContext(bootstrap, { document, localStorage, sessionStorage, window: darkOs });
  expect(document.documentElement).toHaveClass(resolved);
  expect(document.documentElement.style.colorScheme).toBe(resolved);
});

it("uses the generic splash only for a recent profile-opening hint", () => {
  sessionStorage.setItem("wealthfolio-profile-opening", JSON.stringify({ at: Date.now() }));
  runInNewContext(bootstrap, { document, sessionStorage });
  expect(document.documentElement).toHaveClass("profile-opening");
});

it.each([
  null,
  "invalid json",
  JSON.stringify({ at: 0 }),
  JSON.stringify({ at: Date.now() + 60000 }),
])("keeps the normal splash for an absent, malformed, expired, or future hint: %s", (hint) => {
  if (hint !== null) sessionStorage.setItem("wealthfolio-profile-opening", hint);
  runInNewContext(bootstrap, { document, sessionStorage });
  expect(document.documentElement).not.toHaveClass("profile-opening");
});

it("can still boot when presentation storage is unavailable", () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
    throw new Error("Unavailable");
  });
  expect(() => runInNewContext(bootstrap, { document, sessionStorage })).not.toThrow();
  expect(document.documentElement).not.toHaveClass("profile-opening");
});
