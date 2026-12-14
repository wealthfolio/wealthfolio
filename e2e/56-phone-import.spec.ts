import { api, createAccount, uniqueName } from "./api";
import { expect, test, type Page } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";
import { PHONE, tabBar, tapBack } from "./phone";

// The activity import wizard on a phone: one page scroll, the step's actions in
// a bar above the tab bar, mapping by field, review as cards, and Back stepping
// back through the wizard.
test.use(PHONE);

test.beforeEach(async ({ page }) => {
  await completeOnboardingIfNeeded(page);
});

// Symbols the quote fixtures know. One row has no quantity, and one type ("REINVEST")
// needs a type chosen.
const CSV = [
  "date,symbol,quantity,activityType,unitPrice,currency,fee,amount",
  "2026-03-02,AAPL,3,BUY,180.5,USD,0,",
  "2026-03-03,MSFT,2,BUY,410,USD,0,",
  "2026-03-04,NVDA,,BUY,120,USD,0,",
  "2026-03-05,SHOP,4,REINVEST,250,USD,0,",
  "2026-03-06,VOO,1,BUY,500,USD,0,",
].join("\n");

/** The primary button of the wizard's bar above the tab bar. */
const barButton = (page: Page, name: RegExp) =>
  page.getByTestId("phone-step-bar").getByRole("button", { name });

const stepLine = (page: Page) => page.getByTestId("phone-step-progress");

async function openMapping(page: Page) {
  const account = await createAccount(page, { name: uniqueName("Phone import") });
  await gotoAppPath(page, `/import?account=${account.id}`);
  await page.locator('input[type="file"]').setInputFiles({
    name: "phone-import.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(`${CSV}\n`),
  });
  await barButton(page, /Configure Mapping/i).click();
  await expect(stepLine(page)).toContainText("Mapping");
  return account;
}

test("imports a file on a phone, fixing what holds it up on the way", async ({ page }) => {
  test.setTimeout(180_000);
  const account = await openMapping(page);

  // Mapping names what's missing, and fields show by name, not by key.
  await expect(page.getByRole("alert").filter({ hasText: "REINVEST" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Unit price/ })).toBeVisible();
  await expect(barButton(page, /Review Assets/i)).toBeDisabled();
  await page.getByRole("button", { name: /^Activity types/ }).click();
  await page.getByText("REINVEST", { exact: true }).last().click();
  await page.getByRole("option", { name: /^Buy/ }).first().click();
  await expect(page.getByText("REINVEST", { exact: true }).last()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(barButton(page, /Review Assets/i)).toBeEnabled();

  await barButton(page, /Review Assets/i).click();
  const reviewActivities = barButton(page, /Review Activities/i);
  await expect(reviewActivities).toBeEnabled({ timeout: 30_000 });
  await reviewActivities.click();

  // Review opens on the row to fix, with its reason on the card.
  const card = page.getByRole("button", { name: /^NVDA/ });
  await expect(card).toContainText("Quantity must be greater than 0", { timeout: 30_000 });
  await expect(page.getByText(/1 row can.t be imported/)).toBeVisible();

  // Continue doesn't fail silently while a row can't be imported.
  const fixRows = barButton(page, /Fix 1 row/i);
  await expect(fixRows).toBeEnabled();
  await fixRows.click();
  await expect(page.getByText(/Some rows can.t be imported/)).toBeVisible();

  await card.click();
  await page.getByRole("button", { name: /Leave out this row/i }).click();
  await expect(page.getByTestId("phone-step-bar")).toContainText("4 ready to import");

  // Leaving a row out changed the rows since the check, so Continue checks again first
  await barButton(page, /Revalidate & Continue/i).click();
  await expect(page.getByTestId("phone-summary-lead")).toContainText("4");
  await barButton(page, /Import 4 Activities/i).click();
  await expect(page.getByText("Import Complete", { exact: true })).toBeVisible({
    timeout: 60_000,
  });
  await expect(barButton(page, /View Activities/i)).toBeVisible();

  const { data } = await api<{ data: { assetSymbol: string }[] }>(
    page,
    "POST",
    "/activities/search",
    { page: 0, pageSize: 10, accountIdFilter: [account.id] },
  );
  expect(data.map((activity) => activity.assetSymbol).sort()).toEqual([
    "AAPL",
    "MSFT",
    "SHOP",
    "VOO",
  ]);
});

test("Back steps back through the wizard, and leaving it asks first", async ({ page }) => {
  test.setTimeout(120_000);
  await openMapping(page);

  await tapBack(page);
  await expect(stepLine(page)).toContainText("Upload");
  await expect(page).toHaveURL(/\/import/);
  // The file is still chosen.
  await expect(page.getByText("phone-import.csv")).toBeVisible();

  await barButton(page, /Configure Mapping/i).click();
  await expect(stepLine(page)).toContainText("Mapping");

  // Tapping the wizard's tab again would discard it: the wizard asks.
  await tabBar(page).getByRole("link", { name: "Dashboard" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("Cancel Import?");
  await dialog.getByRole("button", { name: /Continue Importing/i }).click();
  await expect(stepLine(page)).toContainText("Mapping");
});

test("a wizard left in another tab is still there after visiting three others", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await openMapping(page);

  const nav = tabBar(page);
  await nav.getByRole("link", { name: "Insights" }).click();
  await expect(page).toHaveURL(/\/insights/);
  await nav.getByRole("link", { name: "Holdings" }).click();
  await expect(page).toHaveURL(/\/holdings/);
  await nav.getByLabel("More options").click();
  await page.getByRole("link", { name: /^Settings$/ }).click();
  await expect(page).toHaveURL(/\/settings/);

  await nav.getByRole("link", { name: "Dashboard" }).click();
  await expect(page).toHaveURL(/\/import/);
  await expect(stepLine(page)).toContainText("Mapping");
  await expect(page.getByRole("button", { name: /^Unit price/ })).toBeVisible();
});

for (const { dir, width } of [
  { dir: "rtl", width: 390 },
  { dir: "ltr", width: 360 },
]) {
  test(`mapping and review fit a ${width}px phone (${dir})`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width, height: 800 });
    const account = await createAccount(page, { name: uniqueName("Phone import fit") });
    await gotoAppPath(page, `/import?account=${account.id}&dir=${dir}`);
    await page.locator('input[type="file"]').setInputFiles({
      name: "phone-import.csv",
      mimeType: "text/csv",
      buffer: Buffer.from(`${CSV.replace("REINVEST", "BUY")}\n`),
    });
    // The shell clips sideways overflow, so the page never scrolls: look for boxes
    // past either side instead, and for an action bar under the tab bar.
    const fits = () =>
      page.evaluate(() => {
        const outside = [...document.querySelectorAll("main *")].filter((element) => {
          const box = element.getBoundingClientRect();
          return box.width > 1 && (box.left < -1 || box.right > window.innerWidth + 1);
        });
        const bar = document.querySelector('[data-testid="phone-step-bar"]');
        const tabBar = document.querySelector('nav[aria-label="Primary navigation"]');
        const barBottom = bar?.getBoundingClientRect().bottom ?? Infinity;
        const limit = tabBar?.getBoundingClientRect().top ?? window.innerHeight;
        return {
          outside: outside.map((element) => element.textContent?.slice(0, 40) ?? element.tagName),
          barAboveTabBar: barBottom <= limit + 1,
        };
      });
    expect(await fits()).toEqual({ outside: [], barAboveTabBar: true });
    await barButton(page, /Configure Mapping/i).click();
    await expect(stepLine(page)).toContainText("Mapping");
    expect(await fits()).toEqual({ outside: [], barAboveTabBar: true });
    await barButton(page, /Review Assets/i).click();
    await barButton(page, /Review Activities/i).click({ timeout: 30_000 });
    await expect(page.getByRole("button", { name: /^NVDA/ })).toBeVisible({ timeout: 30_000 });
    expect(await fits()).toEqual({ outside: [], barAboveTabBar: true });
  });
}
