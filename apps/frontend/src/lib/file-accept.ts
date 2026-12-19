import { usePlatform } from "@/hooks/use-platform";

/**
 * The `accept` value for a file input's picker. The Android app's WebView turns `.csv` into
 * `text/csv` only, while Android labels CSV files `text/comma-separated-values` (or a
 * generic type), so its picker greys out valid files. There the picker shows every file,
 * and the pick is checked with `matchesAccept`.
 */
export function useFilePickerAccept(accept: string): string | undefined {
  const { isTauri, isAndroid } = usePlatform();
  return isTauri && isAndroid ? undefined : accept;
}

/**
 * Whether a file matches an `accept` list of extensions (`.csv`), MIME types (`text/csv`)
 * or MIME wildcards (`image/*`), the way a filtered picker would.
 */
export function matchesAccept(file: File, accept: string): boolean {
  const tokens = accept
    .split(",")
    .map((token) => token.trim().toLowerCase())
    .filter(Boolean);
  if (tokens.length === 0) return true;

  const name = file.name.toLowerCase();
  const type = file.type.toLowerCase();
  return tokens.some((token) => {
    if (token.startsWith(".")) return name.endsWith(token);
    if (token.endsWith("/*")) return type.startsWith(token.slice(0, -1));
    return type === token;
  });
}
