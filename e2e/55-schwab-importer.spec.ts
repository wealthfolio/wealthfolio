import { expect, test, type Page } from "./fixtures";
import { createAccount, uniqueName } from "./api";
import { BASE_URL, completeOnboardingIfNeeded } from "./helpers";

// A Schwab brokerage history is read by its built-in importer: the wizard
// picks it on its own, reads the file under its title line, leaves out the
// total line, and imports the rows once into the account chosen at upload.
// Made-up values, real header.

const HISTORY = [
  '"Transactions  for account Individual ...123 as of 03/02/2026 08:15:00 PM ET"',
  '"Date","Action","Symbol","Description","Quantity","Price","Fees & Comm","Amount"',
  '"02/27/2026","Service Fee","","SERVICE FEE","","","","-$5.00"',
  '"02/17/2026 as of 02/15/2026","Bank Interest","","BANK INT 011626-021526 SCHWAB BANK","","","","$0.42"',
  '"02/03/2026","Promotional Award","","PROMOTIONAL AWARD","","","","$100.00"',
  '"02/02/2026","MoneyLink Transfer","","Tfr SAMPLE BANK, ACCOUNT HOLDER","","","","$2,500.00"',
  '"Transactions Total","","","","","","","$2,595.42"',
].join("\n");

const EQUITY_AWARDS = [
  '"Date","Action","Symbol","Description","Quantity","FeesAndCommissions","DisbursementElection","Amount","AwardDate","AwardId","FairMarketValuePrice","SalePrice","SharesSoldWithheldForTaxes","NetSharesDeposited","Taxes"',
  '"08/14/2026","Lapse","EMPL","Restricted Stock Lapse","30","","","","","","","","","",""',
].join("\n");

async function upload(page: Page, accountId: string, name: string, content: string) {
  await page.goto(`${BASE_URL}/import?account=${accountId}`, { waitUntil: "domcontentloaded" });
  await page.locator('input[type="file"]').setInputFiles({
    name,
    mimeType: "text/csv",
    buffer: Buffer.from(content),
  });
}

async function openImporter(page: Page, accountId: string) {
  await upload(page, accountId, "Individual_XXX123_Transactions.csv", HISTORY);
  const configureMapping = page.getByRole("button", { name: /Configure Mapping/i });
  await expect(configureMapping).toBeEnabled({ timeout: 10_000 });
  await configureMapping.click();
  await expect(page.getByText("Read by the Charles Schwab importer")).toBeVisible();
  await expect(page.getByText(/in the account you chose/)).toBeVisible();
}

async function reviewActivities(page: Page) {
  await page.getByRole("button", { name: /Review Assets/i }).click();
  const review = page.getByRole("button", { name: /Review Activities/i });
  await expect(review).toBeEnabled({ timeout: 30_000 });
  await review.click();
}

interface StoredActivity {
  activityType: string;
  currency: string;
  amount: string | number | null;
}

async function storedActivities(page: Page, accountId: string) {
  const response = await page.request.post(`${BASE_URL}/api/v1/activities/search`, {
    data: { page: 0, pageSize: 50, accountIdFilter: [accountId] },
  });
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { data: StoredActivity[] }).data;
}

test("the Schwab importer reads a history once, under its title line", async ({ page }) => {
  test.setTimeout(180_000);
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, {
    name: uniqueName("Schwab Individual"),
    currency: "USD",
  });

  await openImporter(page, account.id);
  await reviewActivities(page);
  const continueToImport = page.getByRole("button", { name: /Continue to Import/i });
  await expect(continueToImport).toBeEnabled({ timeout: 30_000 });
  await continueToImport.click();
  const importButton = page.getByRole("button", { name: /Import 4 Activit/i });
  await expect(importButton).toBeEnabled({ timeout: 10_000 });
  await importButton.click();
  await expect(page.getByText("Import Complete")).toBeVisible({ timeout: 60_000 });

  const stored = await storedActivities(page, account.id);
  expect(stored.map((activity) => activity.activityType).sort()).toEqual([
    "CREDIT",
    "DEPOSIT",
    "FEE",
    "INTEREST",
  ]);
  for (const activity of stored) expect(activity.currency).toBe("USD");

  // The same file again brings in nothing new.
  await openImporter(page, account.id);
  await reviewActivities(page);
  await expect(page.getByText(/duplicate/i).first()).toBeVisible({ timeout: 30_000 });
  expect(await storedActivities(page, account.id)).toHaveLength(4);
});

test("a Schwab export the importer doesn't read is named on upload", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, {
    name: uniqueName("Schwab Awards"),
    currency: "USD",
  });

  await upload(page, account.id, "EquityAwardsCenter_Transactions.csv", EQUITY_AWARDS);
  await expect(page.getByText("This is a Schwab Equity Awards export")).toBeVisible({
    timeout: 10_000,
  });
  await expect(
    page.getByText(/The Charles Schwab importer reads only the brokerage account/),
  ).toBeVisible();
});
