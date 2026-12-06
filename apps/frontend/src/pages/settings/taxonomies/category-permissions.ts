/**
 * Seeded asset taxonomies that also take categories a user adds; the backend's
 * `EXTENSIBLE_SYSTEM_TAXONOMY_IDS` names the same five.
 */
const EXTENSIBLE_SYSTEM_TAXONOMY_IDS = new Set([
  "asset_classes",
  "industries_gics",
  "regions",
  "instrument_type",
  "risk_category",
]);

// Categories created in the app get a hyphenated UUID; seeded ones carry
// readable codes such as `R1010` or `EQUITY_SECURITY`.
const USER_CATEGORY_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

interface TaxonomyRef {
  id: string;
  isSystem: boolean;
}

function isOwnedByUser(taxonomy: TaxonomyRef): boolean {
  return !taxonomy.isSystem || taxonomy.id === "custom_groups";
}

/** Whether categories can be added to the taxonomy. */
export function canAddCategories(taxonomy: TaxonomyRef): boolean {
  return isOwnedByUser(taxonomy) || EXTENSIBLE_SYSTEM_TAXONOMY_IDS.has(taxonomy.id);
}

/**
 * Whether a category can be moved or deleted: any category of a taxonomy the user
 * owns, and in a seeded taxonomy only the categories the user added.
 */
export function canRestructureCategory(taxonomy: TaxonomyRef, categoryId: string): boolean {
  if (isOwnedByUser(taxonomy)) return true;
  return EXTENSIBLE_SYSTEM_TAXONOMY_IDS.has(taxonomy.id) && USER_CATEGORY_ID.test(categoryId);
}
