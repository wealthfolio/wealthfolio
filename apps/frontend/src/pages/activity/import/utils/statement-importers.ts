import { ImportFormat } from "@/lib/constants";

/**
 * Built-in importers, by the system template each replaces. An account linked
 * to one of these templates gets the importer for a file it recognizes, and
 * picking the template picks the importer. Mirrors core's IMPORTER_TEMPLATES.
 */
const IMPORTER_BY_TEMPLATE: Record<string, string> = {
  system_wealthsimple: "wealthsimple",
  system_schwab: "schwab",
};

/**
 * The columns the mapping step shows for an importer: account and type. An
 * importer whose file names no account imports into the account chosen at
 * upload.
 */
const IMPORTER_FIELD_MAPPINGS: Record<string, Record<string, string | string[]>> = {
  wealthsimple: {
    // The activities export's account column, else the chequing export's.
    [ImportFormat.ACCOUNT]: ["account_id", "account_number"],
    [ImportFormat.ACTIVITY_TYPE]: "activity_type",
    [ImportFormat.SUBTYPE]: "activity_sub_type",
  },
  schwab: {
    [ImportFormat.ACTIVITY_TYPE]: "Action",
  },
};

export function importerForTemplate(templateId: string | null | undefined): string | undefined {
  return templateId ? IMPORTER_BY_TEMPLATE[templateId] : undefined;
}

export function templateForImporter(importerId: string): string | undefined {
  return Object.keys(IMPORTER_BY_TEMPLATE).find(
    (templateId) => IMPORTER_BY_TEMPLATE[templateId] === importerId,
  );
}

export function importerFieldMappings(importerId: string): Record<string, string | string[]> {
  return IMPORTER_FIELD_MAPPINGS[importerId] ?? {};
}

/**
 * What applying a template sets up. An importer's template keeps none of its
 * stored mapping or parse settings: the importer reads the file, and the
 * mapping step shows only its account and type columns.
 */
export function asImporterTemplate<
  T extends {
    id: string;
    fieldMappings: Record<string, string | string[]>;
    activityMappings: Record<string, string[]>;
    symbolMappings: Record<string, string>;
    accountMappings: Record<string, string>;
    symbolMappingMeta: Record<string, unknown>;
    parseConfig?: unknown;
  },
>(template: T): T {
  const importer = importerForTemplate(template.id);
  if (!importer) return template;
  return {
    ...template,
    fieldMappings: importerFieldMappings(importer),
    activityMappings: {},
    symbolMappings: {},
    accountMappings: {},
    symbolMappingMeta: {},
    parseConfig: undefined,
  };
}
