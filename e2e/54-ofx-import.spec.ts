import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { api, createAccount, uniqueName, type ApiAccount } from "./api";
import { expect, test, type Page } from "./fixtures";
import { BASE_URL } from "./helpers";

// OFX and QFX bank and card statements (lot 3 of #2710). The fixtures are
// written from the specification with made-up values; the Rust tests read the
// same files.
const FIXTURES = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "../crates/statement-import/tests/fixtures/ofx",
);
const fixture = (name: string) => readFileSync(path.join(FIXTURES, name));

interface StoredActivity {
  activityType: string;
  amount: string | null;
  description: string | null;
}

async function storedActivities(page: Page, accountId: string) {
  const { data } = await api<{ data: StoredActivity[] }>(page, "POST", "/activities/search", {
    page: 0,
    pageSize: 50,
    accountIdFilter: [accountId],
  });
  return data
    .map(({ activityType, amount, description }) => ({
      activityType,
      amount: Number(amount),
      description,
    }))
    .sort((a, b) => a.amount - b.amount);
}

async function uploadStatement(
  page: Page,
  accountId: string,
  file: { name: string; mimeType: string; fixture: string; content?: Buffer },
  direction: "ltr" | "rtl" = "ltr",
) {
  await page.goto(`${BASE_URL}/import?account=${accountId}&dir=${direction}`, {
    waitUntil: "domcontentloaded",
  });
  await page.locator('input[type="file"]').setInputFiles({
    name: file.name,
    mimeType: file.mimeType,
    buffer: file.content ?? fixture(file.fixture),
  });
  await expect(page.getByText("OFX statement")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Select Format")).toHaveCount(0);
  await page.getByRole("button", { name: /Assign Accounts/i }).click();
}

async function clickWhenEnabled(page: Page, name: RegExp) {
  const button = page.getByRole("button", { name });
  await expect(button).toBeEnabled({ timeout: 30_000 });
  await button.click();
}

async function importReviewed(page: Page, count: number) {
  await clickWhenEnabled(page, /Continue to Import|Revalidate & Continue/i);
  await clickWhenEnabled(page, new RegExp(`Import ${count} Activit`, "i"));
  await expect(page.getByText("Import Complete")).toBeVisible({ timeout: 60_000 });
}

const accountsCard = (page: Page) =>
  page.getByRole("alert").filter({ hasText: "Accounts in this statement" });

test("a bank statement imports once, and an overlapping statement adds only new rows", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const account = await createAccount(page, {
    name: uniqueName("OFX chequing"),
    accountType: "CASH",
    currency: "USD",
  });

  await uploadStatement(page, account.id, {
    name: "statement.ofx",
    mimeType: "application/x-ofx",
    fixture: "bank-statement-sgml.ofx",
  });
  await expect(accountsCard(page)).toContainText("1 of 1 mapped");
  await clickWhenEnabled(page, /Review Transactions/i);
  await importReviewed(page, 3);

  expect(await storedActivities(page, account.id)).toEqual([
    { activityType: "INTEREST", amount: 0.84, description: "Interest paid" },
    { activityType: "WITHDRAWAL", amount: 42.17, description: "Corner Grocery" },
    {
      activityType: "DEPOSIT",
      amount: 2500,
      description: "ACME PAYROLL - Salary & bonus",
    },
  ]);

  // The next statement repeats the January interest; its transaction id matches.
  await uploadStatement(page, account.id, {
    name: "statement.qfx",
    mimeType: "application/vnd.intu.qfx",
    fixture: "bank-statement-later.qfx",
  });
  await clickWhenEnabled(page, /Review Transactions/i);
  await expect(page.getByText("1 duplicate")).toBeVisible({ timeout: 30_000 });
  // Confirm counts only the new rows: the import drops the duplicate by its id.
  await importReviewed(page, 2);

  const stored = await storedActivities(page, account.id);
  expect(stored).toHaveLength(5);
  expect(stored.filter((activity) => activity.activityType === "INTEREST")).toHaveLength(1);
});

test("a statement of several accounts stops at account assignment; a correction isn't applied", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const chequing = await createAccount(page, {
    name: uniqueName("OFX joint chequing"),
    accountType: "CASH",
    currency: "CAD",
  });
  const savings = await createAccount(page, {
    name: uniqueName("OFX savings"),
    accountType: "CASH",
    currency: "CAD",
  });
  // A card account whose number matches the statement's is assigned on its own.
  // The number is new on each attempt: a retry's second card with the same
  // number would make the match ambiguous.
  const cardNumber = `4500${String(Date.now()).slice(-12).padStart(12, "0")}`;
  const statement = Buffer.from(
    fixture("several-accounts.ofx").toString("latin1").replace("4500000000001234", cardNumber),
    "latin1",
  );
  const card = await api<ApiAccount>(page, "POST", "/accounts", {
    name: uniqueName("OFX visa"),
    accountType: "CREDIT_CARD",
    currency: "CAD",
    accountNumber: cardNumber,
    group: null,
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
  });

  await uploadStatement(
    page,
    chequing.id,
    {
      name: "accounts.ofx",
      mimeType: "application/octet-stream",
      fixture: "several-accounts.ofx",
      content: statement,
    },
    "rtl",
  );
  await expect(accountsCard(page)).toContainText("1 of 3 mapped");
  const reviewTransactions = page.getByRole("button", { name: /Review Transactions/i });
  await expect(reviewTransactions).toBeDisabled();

  for (const [reference, target] of [
    ["5550001", chequing],
    ["5550002", savings],
  ] as const) {
    await page
      .getByTestId("statement-account-row")
      .filter({ hasText: reference })
      .getByRole("combobox")
      .click();
    await page.getByPlaceholder("Search accounts...").fill(target.name);
    await page.getByRole("option", { name: target.name }).click();
    await expect(page.getByPlaceholder("Search accounts...")).toHaveCount(0);
  }
  await expect(accountsCard(page)).toContainText("3 of 3 mapped");
  await clickWhenEnabled(page, /Review Transactions/i);

  // The correction is an error until it is skipped; nothing is applied for it.
  await expect(page.getByText("1 error")).toBeVisible({ timeout: 30_000 });
  const correction = page.getByRole("row").filter({ hasText: "Hydro Utility corrected" });
  await correction.getByRole("checkbox", { name: "Select row" }).click();
  await page.getByRole("button", { name: "Skip", exact: true }).click();
  await importReviewed(page, 4);

  expect(await storedActivities(page, chequing.id)).toEqual([
    { activityType: "WITHDRAWAL", amount: 60, description: "Hydro Utility" },
  ]);
  expect(await storedActivities(page, savings.id)).toEqual([
    { activityType: "INTEREST", amount: 1.25, description: "Interest" },
  ]);
  expect(await storedActivities(page, card.id)).toEqual([
    { activityType: "WITHDRAWAL", amount: 23.4, description: "Bookshop" },
    { activityType: "TRANSFER_IN", amount: 200, description: "PAYMENT THANK YOU" },
  ]);
});

test("an investment statement is refused with a message", async ({ page }) => {
  const account = await createAccount(page, {
    name: uniqueName("OFX brokerage"),
    accountType: "SECURITIES",
    currency: "USD",
  });
  await page.goto(`${BASE_URL}/import?account=${account.id}`, { waitUntil: "domcontentloaded" });
  await page.locator('input[type="file"]').setInputFiles({
    name: "brokerage.ofx",
    mimeType: "application/x-ofx",
    buffer: fixture("investment-statement.ofx"),
  });
  await expect(page.getByText(/contains an investment statement/i)).toBeVisible({
    timeout: 15_000,
  });
  await expect(
    page.getByRole("button", { name: /Assign Accounts|Configure Mapping/i }),
  ).toBeDisabled();
});
