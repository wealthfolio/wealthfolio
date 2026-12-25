import { createAccount, createActivity, deposit, getActivity, uniqueName } from "./api";
import { expect, test, type Locator } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";
import { activitySheet, PHONE } from "./phone";

// A phone edits an activity in its own form; picking another type opens the one that saves it.
test.use(PHONE);

test("changes a saved activity's type on a phone", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Change type") });
  await deposit(page, account.id, 1000, "USD");
  const note = uniqueName("Bank charge");
  const { id } = await createActivity(page, {
    accountId: account.id,
    activityType: "WITHDRAWAL",
    activityDate: new Date().toISOString(),
    amount: 40,
    currency: "USD",
    notes: note,
  });
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);
  await page
    .locator('[data-slot="phone-list-row"]')
    .filter({ visible: true, hasText: "Withdrawal" })
    .click();

  const pickType = async (form: Locator, name: string) => {
    await form.getByRole("combobox", { name: "Activity Type", exact: true }).click();
    await form.getByRole("option", { name, exact: true }).click();
  };
  const phoneForm = activitySheet(page, "Update Activity");
  const sheet = page.getByTestId("activity-form-dialog");

  // An unsaved edit is not lost without asking.
  await phoneForm.getByRole("textbox", { name: "Amount", exact: true }).fill("55");
  await pickType(phoneForm, "Fee");
  await page.getByRole("button", { name: "Discard", exact: true }).click();
  await expect(sheet).toBeVisible();

  // Nor is one typed after the type changed: not by closing, nor by picking another type.
  const amount = sheet.getByRole("textbox", { name: "Amount", exact: true });
  const discard = page.getByRole("alertdialog", { name: "Discard changes?", exact: true });
  await amount.fill("55");
  await sheet.getByRole("button", { name: "Close", exact: true }).click();
  await discard.getByRole("button", { name: "Keep Editing", exact: true }).click();
  await expect(discard).toBeHidden();
  await expect(amount).toHaveValue("55");
  await pickType(sheet, "Tax");
  await discard.getByRole("button", { name: "Keep Editing", exact: true }).click();
  await expect(discard).toBeHidden();
  await expect(amount).toHaveValue("55");

  // Choosing the saved type again goes back to the phone's own form.
  await pickType(sheet, "Withdrawal");
  await discard.getByRole("button", { name: "Discard", exact: true }).click();
  await expect(sheet).toBeHidden();

  // With nothing typed, types change without a question.
  await pickType(phoneForm, "Tax");
  await pickType(sheet, "Fee");
  await sheet.getByRole("button", { name: "Update Activity", exact: true }).click();
  await expect(sheet).toBeHidden();

  const saved = await getActivity(page, id);
  expect(saved.activityType).toBe("FEE");
  expect(Number(saved.amount) || Number(saved.fee)).toBe(40);
  expect(saved.comment).toBe(note);
});

test("changes only the type between a cash withdrawal and a transfer on a phone", async ({
  page,
}) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Type only") });
  await deposit(page, account.id, 1000, "USD");
  const { id } = await createActivity(page, {
    accountId: account.id,
    activityType: "WITHDRAWAL",
    activityDate: new Date().toISOString(),
    amount: 40.12345,
    fee: 2,
    currency: "USD",
    notes: uniqueName("Moved"),
  });
  const before = await getActivity(page, id);
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);

  const changeType = async (row: string, type: string) => {
    await page
      .locator('[data-slot="phone-list-row"]')
      .filter({ visible: true, hasText: row })
      .click();
    const form = activitySheet(page, "Update Activity");
    await form.getByRole("combobox", { name: "Activity Type", exact: true }).click();
    await form.getByRole("option", { name: type, exact: true }).click();
    const dialog = page.getByRole("alertdialog", { name: `Change to ${type}` });
    await dialog.getByRole("button", { name: "Save", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(form).toBeHidden();
  };
  const kept = ({ amount, fee, comment, date, accountId }: typeof before) => ({
    amount: Number(amount),
    fee: Number(fee),
    comment,
    date,
    accountId,
  });

  await changeType("Withdrawal", "Transfer");
  let saved = await getActivity(page, id);
  expect(saved.activityType).toBe("TRANSFER_OUT");
  expect(kept(saved)).toEqual(kept(before));

  await changeType("Transfer", "Withdrawal");
  saved = await getActivity(page, id);
  expect(saved.activityType).toBe("WITHDRAWAL");
  expect(kept(saved)).toEqual(kept(before));
});

test("recalculates a trade's total when its side changes on a phone", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Side") });
  await deposit(page, account.id, 1000, "USD");
  const trade = {
    accountId: account.id,
    activityDate: new Date().toISOString(),
    currency: "USD",
    quantity: 5,
    unitPrice: 23,
    fee: 1,
    asset: {
      symbol: uniqueName("SIDE")
        .replace(/[^A-Za-z0-9]/g, "")
        .toUpperCase(),
    },
  };
  const { id } = await createActivity(page, { ...trade, activityType: "SELL" });
  expect(Number((await getActivity(page, id)).amount)).toBe(114);
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);
  await page
    .locator('[data-slot="phone-list-row"]')
    .filter({ visible: true, hasText: "Sell" })
    .click();
  // The space an iPhone keeps free for its home indicator.
  await page.addStyleTag({ content: ":root { --overlay-safe-bottom: 34px; }" });

  const phoneForm = activitySheet(page, "Update Activity");
  const typeRow = (form: Locator) =>
    form.getByRole("combobox", { name: "Activity Type", exact: true });
  await expect(phoneForm).toBeVisible();
  await page.waitForTimeout(500);
  const rowBefore = (await typeRow(phoneForm).boundingBox())!;
  await typeRow(phoneForm).click();
  await phoneForm.getByRole("option", { name: "Buy", exact: true }).click();

  // The row stays where it is, and the button is on screen without scrolling.
  const sheet = page.getByTestId("activity-form-dialog");
  const update = sheet.getByRole("button", { name: "Update Activity", exact: true });
  await expect(update).toBeInViewport({ ratio: 1 });
  await expect(sheet.getByRole("button", { name: /^(Cancel|Update)$/ })).toHaveCount(0);
  await page.waitForTimeout(500);
  const rowAfter = (await typeRow(sheet).boundingBox())!;
  expect(Math.abs(rowAfter.y - rowBefore.y)).toBeLessThanOrEqual(1);

  await update.click();
  await expect(sheet).toBeHidden();
  const saved = await getActivity(page, id);
  expect(saved.activityType).toBe("BUY");
  expect(Number(saved.amount)).toBe(116);
});

test("asks nothing on a phone while only the type changes", async ({ page }) => {
  test.setTimeout(60_000);
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Untouched") });
  await deposit(page, account.id, 1000, "USD");
  await createActivity(page, {
    accountId: account.id,
    activityType: "BUY",
    activityDate: new Date().toISOString(),
    currency: "USD",
    quantity: 5,
    unitPrice: 23,
    fee: 1,
    asset: {
      symbol: uniqueName("SAME")
        .replace(/[^A-Za-z0-9]/g, "")
        .toUpperCase(),
    },
  });
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);
  await page
    .locator('[data-slot="phone-list-row"]')
    .filter({ visible: true, hasText: "Buy" })
    .click();

  // Forms fill in fields of their own as they open, which is not something typed.
  const phoneForm = activitySheet(page, "Update Activity");
  const sheet = page.getByTestId("activity-form-dialog");
  let form = phoneForm;
  for (const name of ["Sell", "Dividend", "Interest", "Split", "Fee", "Dividend", "Buy"]) {
    const row = form.getByRole("combobox", { name: "Activity Type", exact: true });
    await row.click();
    await form.getByRole("option", { name, exact: true }).click();
    form = name === "Buy" ? phoneForm : sheet;
    await expect(form.getByRole("combobox", { name: "Activity Type", exact: true })).toHaveText(
      name,
    );
    await page.waitForTimeout(300);
  }
  await expect(sheet).toBeHidden();
  await expect(page.getByRole("alertdialog")).toBeHidden();
});

test("a trade form scrolls under its header on a phone", async ({ page }) => {
  // A small phone, so the form can scroll that far.
  await page.setViewportSize({ width: 390, height: 667 });
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Under header") });
  await deposit(page, account.id, 1000, "USD");
  await createActivity(page, {
    accountId: account.id,
    activityType: "BUY",
    activityDate: new Date().toISOString(),
    currency: "USD",
    quantity: 5,
    unitPrice: 23,
    asset: {
      symbol: uniqueName("UNDER")
        .replace(/[^A-Za-z0-9]/g, "")
        .toUpperCase(),
    },
  });
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);
  await page
    .locator('[data-slot="phone-list-row"]')
    .filter({ visible: true, hasText: "Buy" })
    .click();

  // Scrolls the switch to the middle of the header, then finds what is drawn there.
  const coveredByHeader = async (form: Locator, option: string) => {
    await expect(form).toBeVisible();
    await page.waitForTimeout(500);
    return form.getByText(option, { exact: true }).evaluate((label) => {
      const sheet = label.closest('[data-slot="sheet-content"]')!;
      const header = sheet.querySelector('[data-slot="sheet-header"]')!.getBoundingClientRect();
      let scroller = label.parentElement!;
      while (
        scroller.scrollHeight <= scroller.clientHeight + 50 ||
        getComputedStyle(scroller).overflowY !== "auto"
      ) {
        scroller = scroller.parentElement!;
      }
      const middle = (box: DOMRect) => box.top + box.height / 2;
      scroller.scrollTop += middle(label.getBoundingClientRect()) - middle(header);
      const box = label.getBoundingClientRect();
      if (box.bottom > header.bottom || box.top < header.top)
        throw new Error("not under the header");
      const top = document.elementFromPoint(box.left + box.width / 2, middle(box));
      return !!top?.closest('[data-slot="sheet-header"]');
    });
  };
  const phoneForm = activitySheet(page, "Update Activity");
  expect(await coveredByHeader(phoneForm, "Buy to Cover")).toBe(true);
  await phoneForm.getByRole("combobox", { name: "Activity Type", exact: true }).click();
  await phoneForm.getByRole("option", { name: "Sell", exact: true }).click();
  expect(await coveredByHeader(page.getByTestId("activity-form-dialog"), "Sell Short")).toBe(true);
});

test("asks before losing something picked, not typed, on a phone", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Picked from") });
  const other = await createAccount(page, { name: uniqueName("Picked to") });
  await deposit(page, account.id, 1000, "USD");
  for (const activityType of ["WITHDRAWAL", "TRANSFER_OUT"]) {
    await createActivity(page, {
      accountId: account.id,
      activityType,
      activityDate: new Date().toISOString(),
      amount: 40,
      currency: "USD",
    });
  }
  await gotoAppPath(page, `/accounts/${account.id}?tab=activities`);

  const form = activitySheet(page, "Update Activity");
  const discard = page.getByRole("alertdialog", { name: "Discard changes?", exact: true });
  const open = (row: string) =>
    page.locator('[data-slot="phone-list-row"]').filter({ visible: true, hasText: row }).click();
  const expectQuestions = async () => {
    await form.getByRole("combobox", { name: "Activity Type", exact: true }).click();
    await form.getByRole("option", { name: "Fee", exact: true }).click();
    await discard.getByRole("button", { name: "Keep Editing", exact: true }).click();
    await expect(discard).toBeHidden();
    await form.getByRole("button", { name: "Close", exact: true }).click();
    await discard.getByRole("button", { name: "Discard", exact: true }).click();
    await expect(form).toBeHidden();
  };

  await open("Withdrawal");
  await form.getByText(account.name).click();
  await form.getByRole("option", { name: other.name }).click();
  await expect(form.getByText(other.name)).toBeVisible();
  await expectQuestions();

  await open("Transfer");
  await form.getByRole("checkbox", { name: "External transfer" }).click();
  await expectQuestions();
});
