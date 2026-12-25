import { api, createAccount, deposit, uniqueName } from "./api";
import { expect, test } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

interface RiskFreeSettings {
  baseCurrency: string;
  riskFreeAssetId?: string;
  riskFreeRatePercent?: string;
}

test("the Risk editor saves a security in RTL and shows it after reloading in LTR", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await completeOnboardingIfNeeded(page);
  const previous = await api<RiskFreeSettings>(page, "GET", "/settings");
  const currency = previous.baseCurrency;
  const account = await createAccount(page, { name: uniqueName("Risk-free account"), currency });
  await deposit(page, account.id, 1000, currency, "2024-01-02T12:00:00Z");
  const name = uniqueName("Cash proxy");
  const asset = await api<{ id: string }>(page, "POST", "/assets", {
    kind: "INVESTMENT",
    name,
    displayCode: `CASH${Date.now().toString(36).toUpperCase()}`,
    quoteMode: "MANUAL",
    quoteCcy: currency,
  });
  await expect
    .poll(
      async () => {
        const result = await api<{ risk: { periodCount?: number } }>(
          page,
          "POST",
          "/performance/history",
          {
            itemType: "account",
            itemId: account.id,
            filter: { type: "account", accountId: account.id },
          },
        );
        return result.risk.periodCount ?? 0;
      },
      { timeout: 60_000 },
    )
    .toBeGreaterThan(1);

  const row = page.getByRole("group", { name: "Risk-free rate" });
  const panel = page.getByRole("dialog", { name: "Risk" });
  try {
    await gotoAppPath(page, `/accounts/${account.id}?dir=rtl`);
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await page.getByRole("button", { name: "Volatility", exact: true }).click();
    await row.getByRole("button", { name: "Edit" }).click();
    await panel.getByRole("radio", { name: /^Security/ }).click();
    await panel.getByRole("combobox", { name: "Choose a security" }).selectOption(asset.id);
    await panel.getByRole("button", { name: "Save" }).click();
    await expect(row).toContainText(name);

    await gotoAppPath(page, `/accounts/${account.id}?dir=ltr`);
    await expect(page.locator("html")).toHaveAttribute("dir", "ltr");
    await page.getByRole("button", { name: "Volatility", exact: true }).click();
    await expect(row).toContainText(name);
    await expect(panel.getByText("Risk-free prices are missing for this period")).toHaveCount(2);
    expect((await api<RiskFreeSettings>(page, "GET", "/settings")).riskFreeAssetId).toBe(asset.id);
  } finally {
    await api(page, "PUT", "/settings", {
      riskFreeAssetId: previous.riskFreeAssetId ?? "",
      riskFreeRatePercent: previous.riskFreeRatePercent ?? "",
    });
  }
});
