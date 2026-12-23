import { api, createAccount, createActivity } from "./api";
import { expect, test } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

test("Holdings keeps lifetime gains when an account closes and reopens the same asset", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await completeOnboardingIfNeeded(page);

  const runId = Date.now().toString(36);
  const symbol = `LIFETIME${runId.toUpperCase()}`;
  const accountA = await createAccount(page, { name: `Lifetime A ${runId}` });
  const accountB = await createAccount(page, { name: `Lifetime B ${runId}` });
  const firstBuy = await createActivity(page, {
    accountId: accountA.id,
    activityType: "BUY",
    activityDate: "2024-01-02T15:00:00Z",
    currency: "USD",
    quantity: 1,
    unitPrice: 100,
    asset: { symbol },
  });
  const assetId = firstBuy.assetId;
  if (!assetId) throw new Error("The first purchase did not establish an asset");
  const asset = { id: assetId };
  await createActivity(page, {
    accountId: accountA.id,
    activityType: "DIVIDEND",
    activityDate: "2024-01-03T15:00:00Z",
    currency: "USD",
    amount: 5,
    asset,
  });
  await createActivity(page, {
    accountId: accountA.id,
    activityType: "SELL",
    activityDate: "2024-01-04T15:00:00Z",
    currency: "USD",
    quantity: 1,
    unitPrice: 120,
    asset,
  });
  await createActivity(page, {
    accountId: accountB.id,
    activityType: "BUY",
    activityDate: "2024-01-05T15:00:00Z",
    currency: "USD",
    quantity: 1,
    unitPrice: 100,
    asset,
  });
  await api(page, "PUT", `/market-data/quotes/${encodeURIComponent(assetId)}`, {
    id: "",
    assetId,
    timestamp: "2024-01-08T15:00:00Z",
    createdAt: new Date().toISOString(),
    open: 100,
    high: 100,
    low: 100,
    close: 100,
    adjclose: 100,
    volume: 0,
    currency: "USD",
    dataSource: "MANUAL",
  });

  const row = page.getByRole("row").filter({ hasText: symbol });
  const realizedPnl = "Realized P&L";
  const cell = async (heading: string) => {
    const header = page.getByRole("columnheader", { name: heading, exact: true });
    await expect(header).toBeVisible();
    const index = await header.evaluate((element) => (element as HTMLTableCellElement).cellIndex);
    return row.getByRole("cell").nth(index);
  };
  const switchScope = async (current: string, next: string) => {
    const selector = page.getByRole("combobox", { name: current });
    await expect(selector).toBeVisible();
    await selector.click();
    const option = page.getByRole("option", { name: next });
    await expect(option).toBeVisible();
    await option.click();
    await page.keyboard.press("Escape");
  };
  const assertLifetime = async (
    quantity: number,
    realized: string,
    total: string,
    rate: string,
  ) => {
    await expect(row).toHaveCount(1);
    const quantityValue = (await cell("Quantity")).locator("span").first();
    await expect
      .poll(async () => (await quantityValue.innerText()).replace(/\p{Bidi_Control}/gu, ""))
      .toBe(String(quantity));
    await expect(await cell(realizedPnl)).toContainText(realized);
    const totalReturn = await cell("Total Return");
    await expect(totalReturn).toContainText(total);
    await expect(totalReturn).toContainText(rate);
  };

  await gotoAppPath(page, "/holdings");
  await expect(row).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "Columns", exact: true }).click();
  await page.getByRole("menuitemcheckbox", { name: realizedPnl, exact: true }).click();
  await page.keyboard.press("Escape");
  await assertLifetime(1, "20.00", "25.00", "12.50%");

  await page.getByRole("button", { name: "Closed", exact: true }).click();
  await expect(await cell(realizedPnl)).toContainText("20.00");
  await page.getByRole("button", { name: "Open", exact: true }).click();

  await switchScope("All Accounts", accountB.name);
  await assertLifetime(1, "0.00", "0.00", "0.00%");
  await switchScope(accountB.name, "All Accounts");

  await createActivity(page, {
    accountId: accountA.id,
    activityType: "BUY",
    activityDate: "2024-01-06T15:00:00Z",
    currency: "USD",
    quantity: 1,
    unitPrice: 100,
    asset,
  });
  await gotoAppPath(page, "/holdings?dir=rtl");
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  await assertLifetime(2, "20.00", "25.00", "8.33%");

  await page.setViewportSize({ width: 390, height: 844 });
  const mobileRow = page.getByRole("link", { name: new RegExp(symbol) });
  await page.getByRole("button", { name: "Display Options" }).click();
  await page.getByRole("switch", { name: "Realized P&L" }).click();
  await expect(mobileRow).toContainText(/Realized P&L.*20\.00/);
  await page.getByRole("button", { name: "Return", exact: true }).click();
  await page.keyboard.press("Escape");
  await expect(mobileRow).toContainText("25.00");
  await expect(mobileRow).toContainText("8.33%");
});
