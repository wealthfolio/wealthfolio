import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";

/** Painted rectangles of every flow label chip, plus the diagram's own bounds. */
async function labelBoxes(page: Page) {
  return page.locator("main svg.recharts-surface").evaluate((svg) => {
    const bounds = svg.getBoundingClientRect();
    const labels = [...svg.querySelectorAll("foreignObject span")]
      .map((span) => ({ text: span.textContent ?? "", rect: span.getBoundingClientRect() }))
      .filter(({ rect }) => rect.width > 0 && rect.height > 0)
      .map(({ text, rect }) => ({
        text,
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
      }));
    const markers = [...svg.querySelectorAll(".nwf-node > rect")];
    const rightmostMarker = Math.max(...markers.map((rect) => rect.getBoundingClientRect().right));
    return {
      bounds: { left: bounds.left, right: bounds.right, top: bounds.top, bottom: bounds.bottom },
      labels,
      rightGutter: bounds.right - rightmostMarker,
    };
  });
}

async function expectLabelsToFit(page: Page, minimumLabels: number) {
  await page.evaluate(() => document.fonts.ready);
  const { bounds, labels, rightGutter } = await labelBoxes(page);
  expect(labels.length).toBeGreaterThanOrEqual(minimumLabels);

  for (const label of labels) {
    expect(label.left, `${label.text} clipped at left`).toBeGreaterThanOrEqual(bounds.left - 1);
    expect(label.right, `${label.text} clipped at right`).toBeLessThanOrEqual(bounds.right + 1);
    expect(label.top, `${label.text} clipped at top`).toBeGreaterThanOrEqual(bounds.top - 1);
    expect(label.bottom, `${label.text} clipped at bottom`).toBeLessThanOrEqual(bounds.bottom + 1);
  }

  for (const [index, a] of labels.entries()) {
    for (const b of labels.slice(index + 1)) {
      const overlaps =
        a.left < b.right - 1 &&
        b.left < a.right - 1 &&
        a.top < b.bottom - 1 &&
        b.top < a.bottom - 1;
      expect(overlaps, `"${a.text}" overlaps "${b.text}"`).toBe(false);
    }
  }
  return rightGutter;
}

for (const dir of ["ltr", "rtl"] as const) {
  for (const width of [960, 640]) {
    test(`flow labels never overlap or clip at card ${width}px, ${dir}`, async ({ page }) => {
      await page.setViewportSize({ width: width + 64, height: 1200 });
      await page.goto(`/e2e/net-worth/?width=${width}&scenario=itemized&dir=${dir}`);
      await expect(page.locator("html")).toHaveAttribute("dir", dir);
      const card = page.getByRole("main", { name: "Net worth card" });
      await card.getByRole("button", { name: "Fluss anzeigen" }).click();

      await expect(card.getByRole("button", { name: /^Investments — / })).toBeVisible();
      await expect(card.getByRole("button", { name: /^3 kleinere Positionen — / })).toBeVisible();
      await expect(card.getByText("Schulden", { exact: true })).toBeVisible();

      await expectLabelsToFit(page, 9);
    });
  }

  test(`phone flow labels fit across the full plot, ${dir}`, async ({ page }) => {
    await page.setViewportSize({ width: 375, height: 1100 });
    await page.goto(`/e2e/net-worth/?scenario=showcase&language=en&locale=en-US&dir=${dir}`);
    await expect(page.locator("html")).toHaveAttribute("dir", dir);
    const card = page.getByRole("main", { name: "Net worth card" });
    await card.getByRole("button", { name: "Show flow" }).click();

    const chart = card.locator("svg.recharts-surface");
    await expect(chart.getByRole("button", { name: /^401\(k\) — / })).toBeVisible();
    await expect(chart.getByText("Net Worth", { exact: true })).toBeVisible();

    const rightGutter = await expectLabelsToFit(page, 10);
    expect(rightGutter).toBeCloseTo(8);
  });
}

test("flow stays expanded across reloads and collapses back to the bar", async ({ page }) => {
  await page.goto("/e2e/net-worth/?scenario=itemized");
  const card = page.getByRole("main", { name: "Net worth card" });
  await card.getByRole("button", { name: "Fluss anzeigen" }).click();
  await expect(card.locator("svg.recharts-surface")).toBeVisible();

  await page.reload();
  await expect(card.locator("svg.recharts-surface")).toBeVisible();
  await card.getByRole("button", { name: "Fluss ausblenden" }).click();
  await expect(card.locator("svg.recharts-surface")).toHaveCount(0);
});

test("privacy hides flow amounts", async ({ page }) => {
  await page.goto("/e2e/net-worth/?scenario=itemized");
  const card = page.getByRole("main", { name: "Net worth card" });
  await card.getByRole("button", { name: "Fluss anzeigen" }).click();
  await page.getByLabel("Hide balances").check();
  await expect(card.getByRole("button", { name: "Investments — ••••" })).toBeVisible();
});

test("showcase fans Investments in by account", async ({ page }) => {
  await page.goto("/e2e/net-worth/?scenario=showcase&language=en&locale=en-US");
  const card = page.getByRole("main", { name: "Net worth card" });
  await card.getByRole("button", { name: "Show flow" }).click();
  for (const account of ["401(k)", "Brokerage", "Roth IRA", "529 Plan"]) {
    await expect(card.getByRole("button", { name: `${account} — `, exact: false })).toBeVisible();
  }
  await expect(card.getByText("401(k)", { exact: true })).toBeVisible();
});

test("selecting the showcase scenario seeds its accounts", async ({ page }) => {
  await page.goto("/e2e/net-worth/?language=en&locale=en-US");
  await page.getByLabel("Scenario").selectOption("showcase");
  const card = page.getByRole("main", { name: "Net worth card" });
  await card.getByRole("button", { name: "Show flow" }).click();
  await expect(card.getByRole("button", { name: /^401\(k\) — / })).toBeVisible();
});
