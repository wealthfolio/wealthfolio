import { describe, expect, it } from "vitest";
import { NAMESPACES } from "./locales";

type Translation = string | Translation[] | { [key: string]: Translation };

const dutch = import.meta.glob<Translation>("./locales/nl/*.json", {
  eager: true,
  import: "default",
});

function flatten(value: Translation, prefix = ""): [string, string][] {
  if (typeof value === "string") return [[prefix, value]];
  return Object.entries(value).flatMap(([key, nested]) =>
    flatten(nested, prefix ? `${prefix}.${key}` : key),
  );
}

const allStrings = Object.entries(dutch).flatMap(([path, translation]) => {
  const namespace = path.replace("./locales/nl/", "").replace(".json", "");
  return flatten(translation).map(([key, value]) => [`${namespace}:${key}`, value] as const);
});

// Placeholder names are English identifiers, not copy.
const copy = (value: string) => value.replace(/{{[^}]+}}/g, "");

/** The term this catalog standardises on, and the alternates it must not mix in. */
const GLOSSARY: readonly {
  concept: string;
  use: string;
  insteadOf: RegExp;
  allowed?: RegExp;
}[] = [
  {
    concept: "Holdings",
    use: "posities",
    insteadOf: /\bholdings?\b/i,
    // GICS "Multi-Sector Holdings" are holding companies.
    allowed: /^taxonomies:categoryNames\.industries_gics\./,
  },
  {
    concept: "Portfolio",
    use: "portefeuille",
    insteadOf: /\bportfolio('s)?\b/i,
  },
  { concept: "Activity", use: "transactie", insteadOf: /\bactiviteiten\b/i },
  {
    concept: "Cost basis",
    use: "aankoopwaarde",
    insteadOf: /kostprijs|kostenbasis|aanschaf/i,
  },
  {
    concept: "Asset class",
    use: "beleggingscategorie",
    insteadOf: /activaklasse|vermogensklasse/i,
  },
  { concept: "Return", use: "rendement", insteadOf: /\breturns?\b/i },
  {
    concept: "Contribution",
    use: "inleg",
    insteadOf: /\bcontributies?\b|\bbijdragen?\b/i,
  },
  { concept: "Payee", use: "tegenpartij", insteadOf: /begunstigde/i },
  {
    concept: "Target allocation",
    use: "streefverdeling",
    insteadOf: /doelverdeling|doelallocatie/i,
  },
];

describe("Dutch catalog", () => {
  it("covers every namespace", () => {
    expect(Object.keys(dutch)).toHaveLength(NAMESPACES.length);
  });

  it.each(GLOSSARY)("uses one term for $concept", ({ use, insteadOf, allowed }) => {
    expect(allStrings.some(([, value]) => value.toLowerCase().includes(use))).toBe(true);
    expect(
      allStrings.filter(([key, value]) => insteadOf.test(copy(value)) && !allowed?.test(key)),
    ).toEqual([]);
  });

  it("addresses the user informally", () => {
    // "{{count}} u geleden" is the abbreviation of "uur".
    expect(allStrings.filter(([, value]) => /\b(u|uw)\b(?! geleden)/i.test(copy(value)))).toEqual(
      [],
    );
  });
});
