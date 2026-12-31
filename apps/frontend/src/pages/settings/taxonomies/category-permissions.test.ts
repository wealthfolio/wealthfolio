import { describe, expect, it } from "vitest";

import { canAddCategories, canRestructureCategory } from "./category-permissions";

const userId = "0b6f8f3e-6a43-4d36-9f43-2f7a1d5c9e01";
const regions = { id: "regions", isSystem: true };
const customGroups = { id: "custom_groups", isSystem: true };
const userTaxonomy = { id: "f3c1", isSystem: false };
const unlisted = { id: "unlisted_system", isSystem: true };

describe("canAddCategories", () => {
  it("opens the seeded asset taxonomies, Custom Groups and user taxonomies", () => {
    expect(canAddCategories(regions)).toBe(true);
    expect(canAddCategories(customGroups)).toBe(true);
    expect(canAddCategories(userTaxonomy)).toBe(true);
    expect(canAddCategories(unlisted)).toBe(false);
  });
});

describe("canRestructureCategory", () => {
  it("lets a seeded taxonomy move or delete only the categories a user added", () => {
    expect(canRestructureCategory(regions, userId)).toBe(true);
    expect(canRestructureCategory(regions, "R1010")).toBe(false);
    expect(canRestructureCategory(regions, "country_DZ")).toBe(false);
  });

  it("lets a taxonomy the user owns move or delete any category", () => {
    expect(canRestructureCategory(customGroups, "anything")).toBe(true);
    expect(canRestructureCategory(userTaxonomy, "R1010")).toBe(true);
  });

  it("keeps an unlisted system taxonomy closed", () => {
    expect(canRestructureCategory(unlisted, userId)).toBe(false);
  });
});
