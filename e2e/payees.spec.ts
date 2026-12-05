import { expect, test, type Page } from "./fixtures";
import {
  api,
  createAccount,
  restoreSpendingSettings,
  useSpendingAccounts,
  type SpendingSettings,
} from "./api";
import { BASE_URL } from "./helpers";

interface Row {
  id: string;
  payee: { name: string } | null;
}

// Put back for the next spec on this worker.
let previousSpending: SpendingSettings | undefined;
test.afterEach(async ({ page }) => {
  if (previousSpending) await restoreSpendingSettings(page, previousSpending);
  previousSpending = undefined;
});

async function spendingAccount(page: Page, name: string) {
  const account = await createAccount(page, { name, accountType: "CASH" });
  previousSpending = await useSpendingAccounts(page, [account.id]);
  return account.id;
}

async function pay(page: Page, accountId: string, activityDate: Date, description: string) {
  const { id } = await api<{ id: string }>(page, "POST", "/activities", {
    accountId,
    activityType: "WITHDRAWAL",
    activityDate: activityDate.toISOString(),
    currency: "USD",
    amount: 12.5,
    fee: 0,
    needsReview: false,
    description,
  });
  return id;
}

for (const direction of ["ltr", "rtl"]) {
  test(`a payee is added while typing, then set on similar transactions (${direction})`, async ({
    page,
  }) => {
    const run = `${direction} ${Date.now().toString(36)}`;
    const accountId = await spendingAccount(page, `Payees ${run}`);
    // Numbers do not count, so the two texts are similar.
    const key = run.replace(" ", "");
    await pay(page, accountId, new Date(), `OWL${key} CAFE 1001`);
    await pay(page, accountId, new Date(), `OWL${key} CAFE 2002`);
    const payees = async () => {
      const { items } = await api<{ items: Row[] }>(
        page,
        "POST",
        "/spending/cash-activities/search",
        { accountIds: [accountId], limit: 10 },
      );
      return items.map((row) => row.payee?.name ?? null).sort();
    };

    await page.goto(`${BASE_URL}/activities?tab=spending&accounts=${accountId}&dir=${direction}`);
    const row = page.locator("tr", { hasText: `OWL${key} CAFE 1001` });
    await row.hover();
    await row.getByRole("button", { name: "Set payee" }).click();
    const name = `Owl Cafe ${run}`;
    await page.getByPlaceholder("Search or add a payee").fill(name);
    await page.getByText(`Add "${name}"`).click();
    await expect(row.getByRole("button", { name: `Change payee: ${name}` })).toBeVisible();
    expect(await payees()).toEqual([null, name].sort());

    const offer = page.locator("[data-sonner-toast]", {
      hasText: "1 similar transaction has no payee.",
    });
    await offer.getByRole("button", { name: "Review" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByText(`OWL${key} CAFE 2002`)).toBeVisible();
    await dialog.getByRole("button", { name: "Apply to 1" }).click();
    await expect(dialog).toHaveCount(0);
    await expect.poll(payees).toEqual([name, name]);

    // A rename shows on both, and the payee still counts them.
    await page.goto(`${BASE_URL}/settings/spending/payees?dir=${direction}`);
    await page.getByRole("searchbox", { name: "Search payees" }).fill(name);
    const listed = page.getByRole("button", { name: new RegExp(`Owl Cafe ${run}`) });
    await expect(listed).toContainText("2 transactions");
    await listed.click();
    const renamed = `Night Owl ${run}`;
    await page.getByLabel("Name", { exact: true }).fill(renamed);
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect.poll(payees).toEqual([renamed, renamed]);
  });

  test(`a found subscription is dismissed, confirmed after all and paused (${direction})`, async ({
    page,
  }) => {
    const run = `${direction} ${Date.now().toString(36)}`;
    const accountId = await spendingAccount(page, `Subscriptions ${run}`);
    const name = `Streaming ${run}`;
    const payee = await api<{ id: string }>(page, "POST", "/spending/payees", { name });
    const today = new Date();
    // A day every month has, and that is not after today.
    const day = Math.min(today.getUTCDate(), 28);
    const activityIds: string[] = [];
    for (const months of [3, 2, 1, 0]) {
      const month = today.getUTCMonth() - months;
      const date = new Date(Date.UTC(today.getUTCFullYear(), month, day));
      activityIds.push(await pay(page, accountId, date, name));
    }
    await api(page, "PUT", "/spending/activity-payees", { activityIds, payeeId: payee.id });

    await page.goto(`${BASE_URL}/insights?tab=spending&stage=recurring&dir=${direction}`);
    // Found payments are listed in place while none is saved; once one is,
    // as on a database earlier specs used, behind Review.
    const dismiss = page.getByRole("button", { name: `Dismiss ${name}` });
    const review = page.getByRole("button", { name: "Review", exact: true });
    await expect(dismiss.or(review)).toBeVisible();
    if (await review.isVisible()) await review.click();
    await expect(page.getByRole("listitem").filter({ has: dismiss })).toContainText(
      "4 payments, last on",
    );
    await dismiss.click();
    await expect(dismiss).toHaveCount(0);
    // The review stays open while others are found.
    if (await page.getByRole("dialog").isVisible()) await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.getByText(/^\d+ dismissed$/).click();
    await page.getByRole("button", { name: `Confirm ${name}` }).click();
    await expect(page.getByRole("button", { name: `Confirm ${name}` })).toHaveCount(0);

    const saved = page.getByRole("button", { name: new RegExp(`${name}.*Every month`) });
    await saved.click();
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Mark as paused", exact: true })
      .click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.getByText(/paused or cancelled$/).click();
    // Earlier runs on this database leave theirs, of which five show at first.
    await expect(page.getByRole("button", { name: /Every month · Paused/ }).first()).toBeVisible();
    const more = page.getByRole("button", { name: "Show more" });
    if ((await more.count()) > 0) await more.first().click();
    await expect(
      page.getByRole("button", { name: new RegExp(`${name}.*Every month · Paused`) }),
    ).toBeVisible();
  });
}
