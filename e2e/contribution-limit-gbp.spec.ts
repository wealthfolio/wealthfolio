import { createAccount, deposit, uniqueName, updateSettings } from "./api";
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
      await deposit(page, account.id, 5000, "GBP");
      const name = uniqueName("ISA");
      await gotoAppPath(page, `/settings/contribution-limits?dir=${dir}`);
      await page.getByRole("button", { name: /^Add (contribution )?limit$/ }).click();
      const dialog = page.getByRole("dialog");
      await dialog.getByLabel("Group name").fill(name);
      await dialog.getByPlaceholder("e.g., 6,000.00").fill("20000");
      await dialog.getByRole("checkbox", { name: account.name }).click();
      const saved = page.waitForResponse(
        (response) =>
          response.url().endsWith("/api/v1/limits") && response.request().method() === "POST",
      );
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      const { id } = await (await saved).json();
      await expect(dialog).toBeHidden();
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
