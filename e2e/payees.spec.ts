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

interface Suggestion {
  name: string;
  activityIds: string[];
}

test("payee suggestions list their transactions, are added, and undone", async ({ page }) => {
  const run = Date.now().toString(36);
  const accountId = await spendingAccount(page, `Suggestions ${run}`);
  // The same text twice: one seen only once is left out.
  const text = `HERON${run} BAKERY`;
  const activityIds = [
    await pay(page, accountId, new Date(), text),
    // Another day: the same payment twice on one day is refused as a duplicate.
    await pay(page, accountId, new Date(Date.now() - 86_400_000), text),
  ].sort();
  const suggestions = await api<Suggestion[]>(page, "GET", "/spending/payee-suggestions");
  const mine = suggestions.find((suggestion) => suggestion.activityIds.includes(activityIds[0]));
  expect([...(mine?.activityIds ?? [])].sort()).toEqual(activityIds);
  const { name } = mine!;
  const payees = async () => {
    const { items } = await api<{ items: Row[] }>(
      page,
      "POST",
      "/spending/cash-activities/search",
      {
        accountIds: [accountId],
        limit: 10,
      },
    );
    return items.map((row) => row.payee?.name ?? null);
  };

  await page.goto(`${BASE_URL}/settings/spending/payees`);
  await page.getByRole("button", { name: "Review", exact: true }).click();
  const dialog = page.getByRole("dialog");
  // Only this run's suggestion: the database has those of earlier specs.
  const all = dialog.getByRole("checkbox").first();
  await all.click();
  if (await dialog.getByRole("checkbox", { name: `Include ${name}` }).isChecked())
    await all.click();
  await dialog.getByRole("checkbox", { name: `Include ${name}` }).click();
  await expect(dialog.getByText("1 selected")).toBeVisible();

  const covered = dialog.getByRole("button", { name: `Show transactions for ${name}` });
  await covered.click();
  await expect(covered).toHaveAttribute("aria-expanded", "true");
  // Listed under the suggestion, inside its row.
  await expect(dialog.locator("li li", { hasText: text })).toHaveCount(2);

  await dialog.getByRole("button", { name: "Add to 2 transactions" }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(payees).toEqual([name, name]);

  const added = page.locator("[data-sonner-toast]", {
    hasText: "Payee updated on 2 transactions",
  });
  await added.getByRole("button", { name: "Undo" }).click();
  await expect.poll(payees).toEqual([null, null]);
  // The payee the accept created went with it.
  const left = await api<{ name: string }[]>(page, "GET", "/spending/payees");
  expect(left.map((payee) => payee.name)).not.toContain(name);
});

test("a transaction is made recurring with an amount that varies", async ({ page }) => {
  const run = Date.now().toString(36);
  const accountId = await spendingAccount(page, `Recurring ${run}`);
  const name = `Water Board ${run}`;
  const payee = await api<{ id: string }>(page, "POST", "/spending/payees", { name });
  const activityId = await pay(page, accountId, new Date(), `WATER${run}`);
  await api(page, "PUT", "/spending/activity-payees", {
    activityIds: [activityId],
    payeeId: payee.id,
  });

  await page.goto(`${BASE_URL}/activities?tab=spending&accounts=${accountId}`);
  const row = page.locator("tr", { hasText: `WATER${run}` });
  await row.hover();
  await row.getByRole("button", { name: "Row actions" }).click();
  await page.getByRole("menuitem", { name: "Make recurring…" }).click();
  const sheet = page.getByRole("dialog");
  await expect(sheet.getByText(name)).toBeVisible();
  await sheet.getByRole("switch", { name: "Amount varies" }).click();
  await sheet.getByRole("radio", { name: "Every month" }).click();
  await sheet.getByRole("button", { name: "Track as recurring" }).click();
  await expect(sheet).toHaveCount(0);
  await expect(
    page.locator("[data-sonner-toast]", { hasText: `${name} is now recurring` }),
  ).toBeVisible();

  const { subscriptions } = await api<{
    subscriptions: { payee: { id: string }; varies: boolean; cadence: string; status: string }[];
  }>(page, "GET", "/spending/subscriptions");
  expect(subscriptions.find((subscription) => subscription.payee.id === payee.id)).toMatchObject({
    varies: true,
    cadence: "monthly",
    status: "active",
  });

  // The row now leads to what was saved.
  await row.hover();
  await row.getByRole("button", { name: "Row actions" }).click();
  await page.getByRole("menuitem", { name: "View recurring" }).click();
  await expect(
    page.getByRole("dialog").getByRole("switch", { name: "Amount varies" }),
  ).toBeChecked();
});

test("the edit grid's payee cell sets a payee, clears it, and puts it back", async ({ page }) => {
  const run = Date.now().toString(36);
  const accountId = await spendingAccount(page, `Grid ${run}`);
  const name = `Grid Grocer ${run}`;
  await api(page, "POST", "/spending/payees", { name });
  await pay(page, accountId, new Date(), `GROCER${run}`);
  const payees = async () => {
    const { items } = await api<{ items: Row[] }>(
      page,
      "POST",
      "/spending/cash-activities/search",
      {
        accountIds: [accountId],
        limit: 10,
      },
    );
    return items.map((row) => row.payee?.name ?? null);
  };

  await page.goto(`${BASE_URL}/activities?tab=spending&accounts=${accountId}`);
  await page.getByTestId("spending-edit-mode-toggle").getByText("Edit mode").click();
  const cell = page.locator('[data-slot="grid-row"]').locator('[data-column-id="payee"]');
  await expect(cell).toHaveCount(1);
  await cell.dblclick();
  await page.getByPlaceholder("Search or add a payee").fill(name);
  await page.getByRole("option", { name }).click();
  await expect(cell).toHaveText(name);
  await expect.poll(payees).toEqual([name]);
  // Saved at once, apart from the grid's edits.
  await expect(page.getByRole("button", { name: "Save changes" })).toHaveCount(0);

  // The cell kept the focus, so Enter opens its list again.
  await expect(cell.locator("[data-focused]")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await page.getByRole("option", { name: "No payee" }).click();
  await expect.poll(payees).toEqual([null]);
  await page
    .locator("[data-sonner-toast]", { hasText: "Payee updated on 1 transaction" })
    .last()
    .getByRole("button", { name: "Undo" })
    .click();
  await expect.poll(payees).toEqual([name]);
  await expect(cell).toHaveText(name);
});
