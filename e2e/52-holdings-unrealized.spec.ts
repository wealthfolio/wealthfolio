import { expect, test } from "./fixtures";
import { api, createAccount, createActivity, deposit, uniqueName } from "./api";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

test.use({ hasTouch: true });

test("mixed holdings show the open gain with a tooltip and preserve row navigation", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await completeOnboardingIfNeeded(page);
  const symbol = "HG" + Date.now().toString(36).toUpperCase();
  const trades = await createAccount(page, { name: uniqueName("Trades") });
  const snapshot = await createAccount(page, { name: uniqueName("Snapshot") });
  await api(page, "PUT", `/accounts/${snapshot.id}`, { ...snapshot, trackingMode: "HOLDINGS" });
  const activityDate = "2026-01-05T12:00:00Z";
  await deposit(page, trades.id, 200, "USD", activityDate);
  const { assetId } = await createActivity(page, {
    accountId: trades.id,
    activityType: "BUY",
    activityDate,
    currency: "USD",
    asset: { symbol },
    quantity: 2,
    unitPrice: 100,
  });
  expect(assetId).toBeTruthy();
  await api(page, "POST", "/snapshots", {
    accountId: snapshot.id,
    snapshotDate: "2026-01-06",
    cashBalances: {},
    holdings: [{ assetId, symbol, quantity: "3", averageCost: "100", currency: "USD" }],
  });
  const timestamp = "2026-01-07T12:00:00Z";
  await api(page, "PUT", `/market-data/quotes/${assetId}`, {
    id: `${symbol}-quote`,
    assetId,
    timestamp,
    createdAt: timestamp,
    currency: "USD",
    dataSource: "MANUAL",
    open: 120,
    high: 120,
    low: 120,
    close: 120,
    adjclose: 120,
    volume: 0,
  });

  // Five shares, cost 500 and value 600. The merged row lacks a complete sales history.
  const hint = "Unrealized gain only. Excludes past sales and income.";
  await page.setViewportSize({ width: 1440, height: 900 });
  await gotoAppPath(page, "/holdings");
  const row = page.getByRole("row").filter({ hasText: symbol });
  await expect(row).toContainText("600.00", { timeout: 30000 });
  const gain = row.locator('[data-slot="tooltip-trigger"]').filter({ hasText: "100.00" });
  await expect(gain).toContainText("20.00%");
  await gain.focus();
  await expect(page.getByRole("tooltip")).toHaveText(hint);
  await page.keyboard.press("Escape");
  await gain.blur();
  await gain.hover();
  await expect(page.getByRole("tooltip")).toHaveText(hint);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("tooltip")).toBeHidden();

  await page.setViewportSize({ width: 390, height: 844 });
  await gotoAppPath(page, "/holdings?dir=rtl");
  const link = page.getByRole("link").filter({ hasText: symbol });
  await expect(link).toHaveAccessibleDescription(hint);
  await expect(link.locator('[tabindex="0"]')).toHaveCount(0);
  await link
    .getByText(/100\.00/)
    .first()
    .tap({ timeout: 10000 });
  await expect(page.getByRole("tooltip")).toHaveText(hint);
  await link.getByText(symbol, { exact: true }).first().tap({ timeout: 5000 });
  await expect(page).toHaveURL(/\/holdings\//);
});
