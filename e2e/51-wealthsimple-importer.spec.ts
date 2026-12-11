import { expect, test, type Page } from "./fixtures";
import { createAccount, uniqueName } from "./api";
import { BASE_URL, completeOnboardingIfNeeded } from "./helpers";

// The Wealthsimple activities export is read by its built-in importer: the
// wizard picks it on its own, asks only which account each of the file's
// accounts is, and imports the rows once. It reads the credit card export
// too. Made-up values, real headers.

const REFERENCE = "WK0000009CAD";

const EXPORT = [
  "effective_date,effective_time,settlement_date,account_id,account_name,account_type,activity_type,activity_sub_type,description,direction,symbol,underlying symbol,name,currency,quantity,unit_price,commission,net_cash_amount",
  `2026-01-02,09:12:44,,${REFERENCE},Main,TFSA,MoneyMovement,EFT,Deposit,,,,,CAD,1500.00,,,1500.00`,
  `2026-01-05,10:00:00,,${REFERENCE},Main,TFSA,FxExchange,-,Converted 700.00 CAD to 500.00 USD,,,,,CAD,-700.00,,,-700.00`,
  `2026-01-05,10:00:00,,${REFERENCE},Main,TFSA,FxExchange,-,Converted 700.00 CAD to 500.00 USD,,,,,USD,500.00,,,500.00`,
  `2026-01-31,23:59:59,,${REFERENCE},Main,TFSA,Interest,-,Interest,,,,,CAD,2.15,,,2.15`,
].join("\n");

const CARD = "Wealthsimple credit card";

const CARD_EXPORT = [
  "transaction_date,account_name,transaction_type,status,merchant,amount,currency,notes,category,tags",
  `2026-02-03,${CARD},Purchase,Completed,Corner Grocer,-42.18,CAD,,Groceries,`,
  `2026-02-05,${CARD},Refund,Completed,Hardware Depot,15.00,CAD,,Home and auto,`,
  `2026-02-10,${CARD},Payment,Completed,,250.00,CAD,,Uncategorized,`,
  `2026-02-14,${CARD},Purchase,Pending,Harbour Hotel,-180.00,CAD,,Hotels,`,
].join("\n");

async function openImporter(page: Page, accountId: string, file = EXPORT) {
  await page.goto(`${BASE_URL}/import?account=${accountId}`, { waitUntil: "domcontentloaded" });
  await page.locator('input[type="file"]').setInputFiles({
    name: "activities-export.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(file),
  });
  const configureMapping = page.getByRole("button", { name: /Configure Mapping/i });
  await expect(configureMapping).toBeEnabled({ timeout: 10_000 });
  await configureMapping.click();
  await expect(page.getByText("Read by the Wealthsimple importer")).toBeVisible();
}

async function assignAccount(page: Page, accountName: string, reference = REFERENCE) {
  const row = page.getByRole("listitem").filter({ hasText: reference });
  await row.getByRole("combobox").click();
  await page.getByPlaceholder("Search accounts...").fill(accountName);
  await page
    .getByRole("option", { name: new RegExp(accountName, "i") })
    .first()
    .click();
}

async function importAll(page: Page, expectedCount: number) {
  await page.getByRole("button", { name: /Review Assets/i }).click();
  const reviewActivities = page.getByRole("button", { name: /Review Activities/i });
  await expect(reviewActivities).toBeEnabled({ timeout: 30_000 });
  await reviewActivities.click();
  const continueToImport = page.getByRole("button", { name: /Continue to Import/i });
  await expect(continueToImport).toBeEnabled({ timeout: 30_000 });
  await continueToImport.click();
  const importButton = page.getByRole("button", {
    name: new RegExp(`Import ${expectedCount} Activit`, "i"),
  });
  await expect(importButton).toBeEnabled({ timeout: 10_000 });
  await importButton.click();
  await expect(page.getByText("Import Complete")).toBeVisible({ timeout: 60_000 });
}

interface StoredActivity {
  activityType: string;
  currency: string;
  amount: string | number | null;
  sourceGroupId?: string | null;
}

async function storedActivities(page: Page, accountId: string) {
  const response = await page.request.post(`${BASE_URL}/api/v1/activities/search`, {
    data: { page: 0, pageSize: 50, accountIdFilter: [accountId] },
  });
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { data: StoredActivity[] }).data;
}

test("the Wealthsimple importer reads its export once and links the conversion", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, {
    name: uniqueName("Wealthsimple TFSA"),
    currency: "CAD",
  });

  await openImporter(page, account.id);
  // The file's account is not one of the app's: the wizard stops until it is assigned.
  await expect(page.getByRole("button", { name: /Review Assets/i })).toBeDisabled();
  await assignAccount(page, account.name);
  await importAll(page, 4);

  const stored = await storedActivities(page, account.id);
  expect(stored.map((activity) => activity.activityType).sort()).toEqual([
    "DEPOSIT",
    "INTEREST",
    "TRANSFER_IN",
    "TRANSFER_OUT",
  ]);
  // The conversion's two legs are linked as one exchange.
  const legs = stored.filter((activity) => activity.activityType.startsWith("TRANSFER_"));
  expect(legs[0].sourceGroupId).toBeTruthy();
  expect(legs[1].sourceGroupId).toBe(legs[0].sourceGroupId);

  // The same file again brings in nothing new.
  await openImporter(page, account.id);
  await assignAccount(page, account.name);
  await page.getByRole("button", { name: /Review Assets/i }).click();
  const reviewActivities = page.getByRole("button", { name: /Review Activities/i });
  await expect(reviewActivities).toBeEnabled({ timeout: 30_000 });
  await reviewActivities.click();
  await expect(page.getByText(/duplicate/i).first()).toBeVisible({ timeout: 30_000 });
  expect(await storedActivities(page, account.id)).toHaveLength(4);
});

test("the Wealthsimple importer reads the credit card export with the card's types", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, {
    name: uniqueName("Wealthsimple card"),
    currency: "CAD",
    accountType: "CREDIT_CARD",
  });

  await openImporter(page, account.id, CARD_EXPORT);
  await assignAccount(page, account.name, CARD);
  await page.getByRole("button", { name: /Review Transactions/i }).click();
  const continueToImport = page.getByRole("button", { name: /Continue to Import/i });
  await expect(continueToImport).toBeEnabled({ timeout: 30_000 });
  await continueToImport.click();
  // The pending charge stays out until it is completed.
  const importButton = page.getByRole("button", { name: /Import 3 Activit/i });
  await expect(importButton).toBeEnabled({ timeout: 10_000 });
  await importButton.click();
  await expect(page.getByText("Import Complete")).toBeVisible({ timeout: 60_000 });

  const stored = await storedActivities(page, account.id);
  expect(stored.map((activity) => activity.activityType).sort()).toEqual([
    "CREDIT",
    "TRANSFER_IN",
    "WITHDRAWAL",
  ]);
});
