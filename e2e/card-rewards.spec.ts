import { expect, test } from "./fixtures";
import {
  api,
  createAccount,
  createActivity,
  getActivity,
  restoreSpendingSettings,
  uniqueName,
  useSpendingAccounts,
} from "./api";
import { gotoAppPath } from "./helpers";

for (const direction of ["ltr", "rtl"]) {
  test(`a statement credit becomes reward income in place (${direction})`, async ({ page }) => {
    if (direction === "rtl") await page.setViewportSize({ width: 390, height: 844 });
    const card = await createAccount(page, {
      name: uniqueName("Reward card"),
      accountType: "CREDIT_CARD",
    });
    const previous = await useSpendingAccounts(page, [card.id]);
    try {
      const notes = uniqueName("Statement credit");
      const credit = await createActivity(page, {
        accountId: card.id,
        activityType: "CREDIT",
        activityDate: new Date().toISOString(),
        currency: "USD",
        amount: 25,
        notes,
      });
      await gotoAppPath(page, `/activities?tab=spending&dir=${direction}`);
      await expect(page.locator("html")).toHaveAttribute("dir", direction);
      if (direction === "rtl") {
        await page.getByRole("button", { name: "Row actions", exact: true }).press("Enter");
        await page.getByRole("button", { name: "Edit", exact: true }).click();
      } else {
        await page.getByText(notes, { exact: true }).click();
      }
      const form = page.getByRole("dialog", { name: "Edit Transaction", exact: true });
      await form.getByRole("combobox", { name: "Type", exact: true }).click();
      await page.getByRole("option", { name: "Cashback, rewards or bonus" }).click();
      await expect(form).toContainText("Income Source");
      await form.getByRole("button", { name: "Pick a category" }).click();
      await page.getByText("Cashback & Rewards", { exact: true }).click();
      await form.getByRole("button", { name: /^Update( Transaction)?$/ }).click();
      await expect(form).not.toBeVisible();
      const saved = await getActivity(page, credit.id);
      expect(saved).toMatchObject({ activityType: "CREDIT", subtype: "BONUS", accountId: card.id });
      expect(Number(saved.amount)).toBe(25);
      const rows = await api<{ accountId: string }[]>(page, "GET", "/spending/cash-activities");
      expect(rows.filter((row) => row.accountId === card.id)).toMatchObject([
        {
          id: credit.id,
          cashFlowBucket: "income",
          visibleSpendingAmount: 0,
          assignments: [{ taxonomyId: "income_sources", categoryId: "cat_income_cashback" }],
        },
      ]);
    } finally {
      await restoreSpendingSettings(page, previous);
    }
  });
}
