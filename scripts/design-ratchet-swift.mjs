// What the design ratchet counts in the native Apple app's Swift sources
// (apps/apple/App): text sizes set in points instead of the type scale, colours
// that bypass the theme's roles, and a holding's local-currency percentage, which
// belongs beside a local amount and was once shown beside a base one.
//
// The theme itself (App/Themes) is where colours are defined, so it is not
// scanned. Comments are ignored. A size that follows the reader's text size
// through @ScaledMetric still counts; record it with --update.

const systemColors =
  "red|orange|yellow|green|mint|teal|cyan|blue|indigo|purple|pink|brown|gray|black|white";

// Color.red, a bare .red passed as a style, and colours built from numbers.
const rawColor = new RegExp(
  [
    `\\bColor\\.(?:${systemColors})\\b`,
    `[(,:?]\\s*\\.(?:${systemColors})\\b`,
    `\\bColor\\(\\s*(?:\\.sRGB|red:|white:|hue:|hex:|rgb:|light:|0x|#colorLiteral)`,
    `\\b(?:UIColor|NSColor)\\(`,
    `#colorLiteral\\(`,
  ].join("|"),
  "g",
);
const fixedTextSize = /\.system\(\s*size:/g;
const localGainPercent = /\b(?:totalGainPct|unrealizedGainPct|totalReturnPct)\b/g;

function code(source) {
  return (
    source
      .split("\n")
      .map((line) => line.replace(/\/\/.*$/, ""))
      .join("\n")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      // A switch case named like a colour (`case .red, .green:`) is not one.
      .replace(/\bcase\s+[^:\n]*:/g, "")
  );
}

const count = (pattern) => (source) => [...code(source).matchAll(pattern)].length;

export const swiftFixedTextSizes = count(fixedTextSize);
export const swiftRawColors = count(rawColor);
export const swiftLocalGainPercents = count(localGainPercent);

export const swiftScopes = ["apps/apple/App"];

export function isScannedSwift(file) {
  return file.endsWith(".swift") && !file.startsWith("apps/apple/App/Themes/");
}

export const swiftMeasures = {
  swiftFixedTextSizes: {
    count: swiftFixedTextSizes,
    label: "Swift text sizes in points",
    fix: "use Theme.text2XS to Theme.textDisplay; a size that scales with the reader's text size is recorded with --update",
  },
  swiftRawColors: {
    count: swiftRawColors,
    label: "Swift raw colours",
    fix: "use a theme role (Theme.foreground, Theme.gain, Theme.chart[0]); a new role goes in the web theme first",
  },
  swiftLocalGainPercents: {
    count: swiftLocalGainPercents,
    label: "Swift local gain percentages",
    fix: "beside a base-currency amount use holding.baseRatios; the Pct fields match local amounts",
  },
};
