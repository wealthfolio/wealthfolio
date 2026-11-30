import fs from "node:fs";
import path from "node:path";
import type { Plugin } from "vite";

const UI_SRC_DIR = path.resolve(import.meta.dirname, "../../../packages/ui/src");
const ALIAS_RE = /^(\w+)\s+as\s+(\w+)$/;

function resolveModuleFile(baseDir: string, specifier: string): string | null {
  const base = path.resolve(baseDir, specifier);
  for (const candidate of [
    base,
    `${base}.ts`,
    `${base}.tsx`,
    path.join(base, "index.ts"),
    path.join(base, "index.tsx"),
  ]) {
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
      return candidate;
    }
  }
  return null;
}

function collectExports(
  filePath: string,
  map: Map<string, string>,
  visited = new Set<string>(),
): void {
  if (visited.has(filePath)) return;
  visited.add(filePath);

  const source = fs.readFileSync(filePath, "utf8");
  const dir = path.dirname(filePath);

  // Follow `export * from "./..."`
  for (const match of source.matchAll(/export\s+\*\s+from\s+["'](\.[^"']+)["']/g)) {
    const target = resolveModuleFile(dir, match[1]);
    if (target) collectExports(target, map, visited);
  }

  // Follow `export { a, b as c } from "./..."`
  for (const match of source.matchAll(
    /export\s+(?:type\s+)?\{([^}]+)\}\s+from\s+["'](\.[^"']+)["']/g,
  )) {
    const target = resolveModuleFile(dir, match[2]);
    for (const part of match[1].split(",")) {
      const trimmed = part.trim().replace(/^type\s+/, "");
      if (!trimmed) continue;
      const aliasMatch = ALIAS_RE.exec(trimmed);
      const originalName = aliasMatch ? aliasMatch[1] : trimmed;
      const exportedName = aliasMatch ? aliasMatch[2] : trimmed;
      // Keep renamed or default-to-named re-exports pointing at this file so
      // the exported binding name matches what callers import.
      const leaf = aliasMatch && originalName !== exportedName ? filePath : (target ?? filePath);
      if (/^\w+$/.test(exportedName) && !map.has(exportedName)) {
        map.set(exportedName, leaf);
      }
    }
  }

  // Direct exports (values + types/interfaces so bare type imports do not fall
  // back to the barrel before TS erases them).
  for (const match of source.matchAll(
    /export\s+(?:declare\s+)?(?:async\s+)?(?:const|let|var|function|class|enum|interface|type)\s+(\w+)/g,
  )) {
    if (!map.has(match[1])) {
      map.set(match[1], filePath);
    }
  }

  // Local `export { a, b as c }` (not re-exports with `from`)
  for (const match of source.matchAll(/export\s+(?:type\s+)?\{([^}]+)\}(?!\s*from\b)/g)) {
    for (const part of match[1].split(",")) {
      const trimmed = part.trim().replace(/^type\s+/, "");
      if (!trimmed) continue;
      const aliasMatch = ALIAS_RE.exec(trimmed);
      const exportedName = aliasMatch ? aliasMatch[2] : trimmed;
      if (/^\w+$/.test(exportedName) && !map.has(exportedName)) {
        map.set(exportedName, filePath);
      }
    }
  }
}

let cachedExportMap: Map<string, string> | null = null;

export function getUiExportMap(): Map<string, string> {
  if (!cachedExportMap) {
    cachedExportMap = new Map();
    collectExports(path.join(UI_SRC_DIR, "index.ts"), cachedExportMap);
  }
  return cachedExportMap;
}

const UI_NAMED_IMPORT_RE = /import\s+(?!type\b)\{([^}]+)\}\s+from\s+["']@wealthfolio\/ui["']\s*;?/g;

/**
 * Test-only Vite plugin that rewrites named imports from the `@wealthfolio/ui`
 * barrel directly to their leaf source files, avoiding re-evaluating all 87+ UI
 * component modules (Recharts, Motion, Base UI, icons, etc.) per test file.
 *
 * Only attached to Vitest projects whose tests do not call `vi.mock("@wealthfolio/ui")`.
 */
export function vitestUiBarrelPlugin(): Plugin {
  const exportMap = getUiExportMap();
  return {
    name: "wealthfolio:vitest-ui-barrel",
    enforce: "pre",
    transform(code, id) {
      if (!code.includes("@wealthfolio/ui") || id.includes("node_modules")) {
        return null;
      }

      let changed = false;
      const transformed = code.replace(UI_NAMED_IMPORT_RE, (fullMatch, specifiersRaw: string) => {
        const byTarget = new Map<string, string[]>();
        const fallback: string[] = [];

        for (const raw of specifiersRaw.split(",")) {
          const item = raw.trim();
          if (!item) continue;
          if (item.startsWith("type ")) {
            // Type-only specifiers are erased by TS; keep in fallback or skip safely.
            fallback.push(item);
            continue;
          }
          const aliasMatch = ALIAS_RE.exec(item);
          const importedName = aliasMatch ? aliasMatch[1] : item;
          const target = exportMap.get(importedName);
          if (target) {
            const list = byTarget.get(target) ?? [];
            list.push(item);
            byTarget.set(target, list);
          } else {
            fallback.push(item);
          }
        }

        if (byTarget.size === 0) {
          return fullMatch;
        }

        changed = true;
        const lines: string[] = [];
        for (const [target, items] of byTarget) {
          lines.push(`import { ${items.join(", ")} } from ${JSON.stringify(target)};`);
        }
        if (fallback.length > 0) {
          // If only type-only imports remain, preserve them as `import type` so
          // Vite does not load the runtime barrel for erased types.
          const allTypes = fallback.every((item) => item.startsWith("type "));
          if (allTypes) {
            const stripped = fallback.map((item) => item.slice(5).trim());
            lines.push(`import type { ${stripped.join(", ")} } from "@wealthfolio/ui";`);
          } else {
            lines.push(`import { ${fallback.join(", ")} } from "@wealthfolio/ui";`);
          }
        }
        return lines.join("\n");
      });

      return changed ? { code: transformed, map: null } : null;
    },
  };
}
