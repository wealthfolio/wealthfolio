import { randomUUID } from "node:crypto";
import { api, type ApiAccount } from "./api";
import { expect, test } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

for (const direction of ["ltr", "rtl"]) {
  test(`delete and explicitly restore a broker account (${direction})`, async ({ page }) => {
    await completeOnboardingIfNeeded(page);
    if (direction === "rtl") await page.setViewportSize({ width: 390, height: 1000 });

    const providerAccountId = randomUUID();
    const name = `Broker restore ${providerAccountId.slice(0, 8)}`;
    const original = await api<ApiAccount>(page, "POST", "/accounts", {
      name,
      currency: "USD",
      accountType: "SECURITIES",
      provider: "SNAPTRADE",
      providerAccountId,
      isActive: true,
      isDefault: false,
      trackingMode: "TRANSACTIONS",
    });

    await gotoAppPath(page, `/settings/accounts?dir=${direction}`);
    const accountRow = page.getByRole("listitem").filter({ hasText: name });
    await accountRow.getByRole("button", { name: "Open", exact: true }).click();
    await page.getByRole("menuitem", { name: "Delete", exact: true }).click();

    const deleteDialog = page.getByRole("alertdialog");
    await expect(deleteDialog.getByText(/activities and links on paired devices/)).toBeVisible();
    await deleteDialog.getByRole("button", { name: "Delete", exact: true }).click();

    const deleted = page.getByRole("region", { name: "Deleted broker accounts" });
    await expect(deleted.getByText(name, { exact: false })).toBeVisible();
    await deleted.getByRole("button", { name: "Restore", exact: true }).click();
    await expect(deleted.getByText(name, { exact: false })).toHaveCount(0);
    await expect(accountRow).toBeVisible();

    const accounts = await api<ApiAccount[]>(page, "GET", "/accounts");
    const restored = accounts.find((account) => account.name === name);
    expect(restored?.id).toBeTruthy();
    expect(restored?.id).not.toBe(original.id);
  });
}
