import { createAccount, createContributionLimit, deposit, uniqueName, updateSettings } from "./api";
import { expect, test } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

for (const dir of ["ltr", "rtl"]) {
  test(`a GBP limit stays in pounds when deposit progress is unavailable (${dir})`, async ({
    page,
  }) => {
    test.setTimeout(60_000);
    await completeOnboardingIfNeeded(page);
    await page.setViewportSize({ width: dir === "rtl" ? 390 : 1440, height: 1000 });
    const previous = await updateSettings(page, { baseCurrency: "GBP" });
    try {
      const account = await createAccount(page, { name: uniqueName("GBP"), currency: "GBP" });
      const year = new Date().getFullYear();
      await deposit(page, account.id, 5000, "GBP", `${year}-06-15T12:00:00Z`);
      const name = uniqueName("ISA");
      const { id } = await createContributionLimit(page, {
        groupName: name,
        contributionYear: year,
        limitAmount: 20000,
        accountIds: account.id,
      });
      await gotoAppPath(page, `/settings/contribution-limits?dir=${dir}`);
      const card = page.locator('[data-slot="card"]').filter({ hasText: name });
      await expect(card.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "25");
      await page.reload();
      await expect(card).toContainText("£20,000.00");
      await expect(card).toContainText("£5,000.00");

      // Only the progress request fails. The saved limit and settings still load normally.
      await page.route(`**/api/v1/limits/${id}/deposits`, (route) => route.abort("failed"));
      await page.reload();
      await expect(card.getByRole("status")).toContainText("Error calculating deposits", {
        timeout: 15_000,
      });
      await expect(card).toContainText("£20,000.00");
      await expect(card).not.toContainText("$");
      await expect(card.getByRole("progressbar")).toHaveCount(0);
    } finally {
      await updateSettings(page, previous);
    }
  });
}
