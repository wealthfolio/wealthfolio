import assert from "node:assert/strict";
import { test } from "node:test";

import {
  isScannedSwift,
  swiftFixedTextSizes,
  swiftLocalGainPercents,
  swiftRawColors,
} from "./design-ratchet-swift.mjs";

test("counts text sizes set in points", () => {
  assert.equal(swiftFixedTextSizes(`Text(name).font(.system(size: 34, weight: .regular))`), 1);
  assert.equal(swiftFixedTextSizes(`.font(Font.system(size: isCash ? 15 : 16))`), 1);
  assert.equal(swiftFixedTextSizes(`.font(.system( size: heroSize))`), 1);
});

test("leaves the type scale and icon sizes alone", () => {
  assert.equal(swiftFixedTextSizes(`Text(name).font(Theme.textSM.weight(.semibold))`), 0);
  assert.equal(swiftFixedTextSizes(`Font.system(.body, design: Theme.fontDesign)`), 0);
  assert.equal(swiftFixedTextSizes(`Label(title, ph: "ph-plus", size: 20)`), 0);
  assert.equal(swiftFixedTextSizes(`// was .font(.system(size: 34))`), 0);
});

test("counts colours that bypass the theme", () => {
  assert.equal(swiftRawColors(`.foregroundStyle(.red)`), 1);
  assert.equal(swiftRawColors(`.fill(Color.black.opacity(0.2))`), 1);
  assert.equal(swiftRawColors(`.background(isOn ? .green : Theme.card)`), 1);
  assert.equal(swiftRawColors(`.shadow(color: .black.opacity(0.1), radius: 2)`), 1);
  assert.equal(swiftRawColors(`let tint = Color(red: 0.2, green: 0.4, blue: 0.6)`), 1);
  assert.equal(swiftRawColors(`Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 1)`), 1);
  assert.equal(swiftRawColors(`let ink = UIColor(white: 0, alpha: 1)`), 1);
  assert.equal(swiftRawColors(`Color(light: 0x4A4A4A, dark: 0x3A3A3E)`), 1);
});

test("leaves theme roles and look-alikes alone", () => {
  assert.equal(swiftRawColors(`.foregroundStyle(Theme.destructive)`), 0);
  assert.equal(swiftRawColors(`.foregroundStyle(Theme.gain.opacity(0.8))`), 0);
  assert.equal(swiftRawColors(`.fill(.clear)`), 0);
  assert.equal(swiftRawColors(`.foregroundStyle(.secondary)`), 0);
  // A parameter or case named like a colour is not a colour.
  assert.equal(swiftRawColors(`case .green: Theme.success`), 0);
  assert.equal(swiftRawColors(`case .red, .green: Theme.success`), 0);
  assert.equal(swiftRawColors(`GainColors(rawValue: "red-up")`), 0);
  assert.equal(swiftRawColors(`/* .foregroundStyle(.red) */ // Color.blue`), 0);
});

test("counts a holding's local percentage", () => {
  assert.equal(
    swiftLocalGainPercents(
      `GainText(amount: holding.totalGain?.base, percent: holding.totalGainPct)`,
    ),
    1,
  );
  assert.equal(
    swiftLocalGainPercents(`GainText(amount: gain.base, percent: holding.baseRatios.totalGain)`),
    0,
  );
  // The day's change has no base ratio: its percentage is the price's.
  assert.equal(swiftLocalGainPercents(`percent: holding.dayChangePct`), 0);
});

test("scans the app's Swift files but not the theme's own", () => {
  assert.equal(isScannedSwift("apps/apple/App/Dashboard/SpendingPage.swift"), true);
  assert.equal(isScannedSwift("apps/apple/App/Themes/GeneratedThemes.swift"), false);
  assert.equal(isScannedSwift("apps/apple/App/Resources/Localizable.xcstrings"), false);
});
