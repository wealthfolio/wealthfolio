import * as Lucide from "lucide-react";

import { CATEGORY_ICON_NAMES, resolveCategoryIcon } from "./category-icons";

const lucideIcons = new Set<unknown>(Object.values(Lucide));
const fallback = resolveCategoryIcon(null);

describe("resolveCategoryIcon", () => {
  it("resolves every pickable icon name without falling back to Tag", () => {
    const fallbacks = CATEGORY_ICON_NAMES.filter(
      (name) => name !== "Tag" && resolveCategoryIcon(name) === fallback,
    );

    expect(fallbacks).toEqual([]);
  });

  it("draws every pickable icon from Lucide", () => {
    const notLucide = CATEGORY_ICON_NAMES.filter(
      (name) => !lucideIcons.has(resolveCategoryIcon(name)),
    );

    expect(notLucide).toEqual([]);
  });

  // New budget groups get Folder; the seeded Wants group uses Sparkles and the
  // seeded Short-Term Savings category uses Wallet.
  it.each(["Folder", "Sparkles", "Wallet"])("resolves the default icon %s", (name) => {
    expect(resolveCategoryIcon(name)).not.toBe(fallback);
  });

  it("falls back to the Lucide Tag for unknown names", () => {
    expect(resolveCategoryIcon("NotAnIcon")).toBe(Lucide.Tag);
    expect(resolveCategoryIcon(null)).toBe(Lucide.Tag);
  });
});
