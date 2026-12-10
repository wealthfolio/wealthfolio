import { expect, test, type Page } from "./fixtures";
import { createAccount, uniqueName } from "./api";
import { BASE_URL, loginIfNeeded } from "./helpers";

// "Continue to Import" means the review's check still stands: it must not run
// the check again, and must not pass rows that still have errors.

async function openReview(page: Page) {
  await loginIfNeeded(page);
  const account = await createAccount(page, {
    name: uniqueName("Review continue"),
    accountType: "CASH",
  });
  await page.goto(`${BASE_URL}/import?account=${account.id}`);
  await page.locator('input[type="file"]').setInputFiles({
    name: "transactions.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(
      "date,activityType,amount,currency\n2024-01-15,DEPOSIT,10,USD\n2024-01-16,DEPOSIT,20,USD\n",
    ),
  });
  await page.getByRole("button", { name: /Configure Mapping/i }).click();
  await page.getByRole("button", { name: /Review Transactions/i }).click();
}

test("continues to import without checking unchanged rows again", async ({ page }) => {
  test.setTimeout(120_000);
  let checks = 0;
  await page.route("**/api/v1/activities/import/check", async (route) => {
    checks++;
    await route.continue();
  });

  await openReview(page);
  const continueToImport = page.getByRole("button", { name: /Continue to Import/i });
  await expect(continueToImport).toBeEnabled({ timeout: 30_000 });
  expect(checks).toBe(1);

  await continueToImport.click();
  const importButton = page.getByRole("button", { name: /Import 2 Activit/i });
  await expect(importButton).toBeEnabled();
  expect(checks).toBe(1);

  await importButton.click();
  await expect(page.getByText("Import Complete", { exact: true })).toBeVisible({
    timeout: 60_000,
  });
});

test("stays on review while a checked row has an error", async ({ page }) => {
  test.setTimeout(120_000);
  let checks = 0;
  await page.route("**/api/v1/activities/import/check", async (route) => {
    checks++;
    const { activities } = route.request().postDataJSON() as {
      activities: { lineNumber: number }[];
    };
    await route.fulfill({
      json: activities.map((activity) =>
        activity.lineNumber === 2
          ? { ...activity, isValid: false, errors: { amount: ["Amount is not allowed"] } }
          : { ...activity, isValid: true },
      ),
    });
  });

  await openReview(page);
  await expect(page.getByText("1 row needs fixing")).toBeVisible({ timeout: 30_000 });
  const continueToImport = page.getByRole("button", { name: /Continue to Import/i });
  await expect(continueToImport).toBeEnabled();

  await continueToImport.click();
  // Advancing replaces this button at once; Confirm's own button only shows
  // after the step's exit animation.
  await expect(continueToImport).toBeEnabled();
  await expect(page.getByText("1 row needs fixing")).toBeVisible();
  await expect(page.getByRole("button", { name: /Import \d+ Activit/i })).toHaveCount(0);
  expect(checks).toBe(1);
});
