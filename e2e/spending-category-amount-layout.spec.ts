import { randomUUID } from "node:crypto";
import {
  api,
  createAccount,
  createActivity,
  restoreSpendingSettings,
  uniqueName,
  updateSettings,
  useSpendingAccounts,
} from "./api";
import { expect, test } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";
import { PHONE } from "./phone";

test.use({ ...PHONE, viewport: { width: 320, height: 844 } });

test("Spending amounts stay on one line with Extra Large text in LTR and RTL", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const previousSettings = await updateSettings(page, {
    language: "en",
    baseCurrency: "USD",
    formattingRegion: "CA",
    currencyFormattingRegions: {},
    textSize: "extra-large",
  });
  try {
    const account = await createAccount(page, {
      name: uniqueName("Spending layout"),
      accountType: "CASH",
      currency: "USD",
    });
    const previousSpending = await useSpendingAccounts(page, [account.id]);
    try {
      const category = await api<{ id: string }>(page, "POST", "/taxonomies/categories", {
        taxonomyId: "spending_categories",
        name: uniqueName("Travel"),
        key: randomUUID(),
        color: "#336699",
        sortOrder: 0,
      });
      const longAmount = 9_876_543.21;
      const activity = await createActivity(page, {
        accountId: account.id,
        activityType: "WITHDRAWAL",
        activityDate: new Date().toISOString(),
        currency: "USD",
        amount: longAmount,
      });
      await api(page, "PUT", `/spending/activities/${activity.id}/splits`, [
        {
          taxonomyId: "spending_categories",
          categoryId: category.id,
          amount: String(longAmount),
          sortOrder: 0,
        },
      ]);
      await createActivity(page, {
        accountId: account.id,
        activityType: "WITHDRAWAL",
        activityDate: new Date().toISOString(),
        currency: "USD",
        amount: 200,
      });

      for (const direction of ["ltr", "rtl"]) {
        await gotoAppPath(page, `/?tab=spending&dir=${direction}`);
        await expect(page.locator("html")).toHaveAttribute("dir", direction);
        await expect(page.locator("html")).toHaveAttribute("data-text-size", "extra-large");
        const card = page
          .getByRole("heading", { name: "Where it went", exact: true })
          .locator("../../..");
        // Categories without an explicit budget group appear under Other.
        await card.getByRole("button", { name: /^Other /i }).click();

        for (const value of ["US$9,876,543.21", "US$200.00", "US$9,876,743.21"]) {
          // RTL formatting adds directional isolates around the amount.
          const amount = card.getByText(value);
          await expect(amount).toBeVisible();
          await expect(amount).toHaveCSS("white-space", "nowrap");
          const layout = await amount.evaluate((element) => {
            const row = element.closest("a, button");
            if (!row) throw new Error("Expected an amount in a category row");
            const range = document.createRange();
            range.selectNodeContents(element);
            const text = range.getBoundingClientRect();
            const bounds = row.getBoundingClientRect();
            return {
              value: element.textContent?.replace(/\p{Bidi_Control}/gu, ""),
              lineCount: new Set(Array.from(range.getClientRects(), (rect) => rect.top)).size,
              overflow: Math.max(
                -text.left,
                text.right - window.innerWidth,
                bounds.left - text.left,
                text.right - bounds.right,
                element.scrollWidth - element.clientWidth,
              ),
            };
          });
          expect(layout.value).toBe(value);
          expect(layout.lineCount).toBe(1);
          expect(layout.overflow).toBeLessThanOrEqual(1);
        }
      }
    } finally {
      await restoreSpendingSettings(page, previousSpending);
    }
  } finally {
    await updateSettings(page, {
      ...previousSettings,
      textSize: previousSettings.textSize ?? "default",
      currencyFormattingRegions: previousSettings.currencyFormattingRegions ?? {},
    });
  }
});
