import { createAccount, deposit, uniqueName } from "./api";
import { expect, test, type Locator, type Page } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";
import { activitySheet, PHONE } from "./phone";

// Holding a finger on something: an activity's menu, and a row of the reorder dialog.
test.use(PHONE);

interface Point {
  x: number;
  y: number;
}

async function centre(target: Locator): Promise<Point> {
  const box = await target.boundingBox();
  if (!box) throw new Error("target is not on screen");
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

/** A finger that rests for `holdMs`, moves to `to`, then lifts. */
async function touch(page: Page, from: Point, { holdMs = 0, to = from } = {}) {
  const cdp = await page.context().newCDPSession(page);
  const send = (type: "touchStart" | "touchMove" | "touchEnd", points: Point[]) =>
    cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points });
  await send("touchStart", [from]);
  await page.waitForTimeout(holdMs);
  for (let step = 1; to !== from && step <= 20; step++) {
    const at = step / 20;
    await send("touchMove", [
      { x: from.x + (to.x - from.x) * at, y: from.y + (to.y - from.y) * at },
    ]);
    await page.waitForTimeout(16);
  }
  await send("touchEnd", []);
  await cdp.detach();
}

test("a tap that closes an activity's menu does not open an activity", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Hold menu") });
  for (const amount of [101, 102, 103]) await deposit(page, account.id, amount, "USD");
  await gotoAppPath(page, "/activities");

  const rows = page.locator('[data-slot="phone-list-row"]').filter({ visible: true });
  await expect(rows.nth(2)).toBeVisible();
  const menu = page.getByRole("dialog", { name: "Actions", exact: true });
  const sheet = activitySheet(page, "Update Activity");
  const held = await centre(rows.first());
  const heldBox = (await rows.first().boundingBox())!;

  // On the held row, where that row keeps its hidden button, and on another row.
  const outside: Point[] = [
    { x: 30, y: held.y },
    { x: heldBox.x + heldBox.width - 20, y: held.y },
    { x: 30, y: (await centre(rows.nth(2))).y },
  ];
  for (const point of outside) {
    await touch(page, held, { holdMs: 700 });
    await expect(menu).toBeVisible();
    await page.waitForTimeout(400);
    await touch(page, point);
    await expect(menu).toBeHidden();
    await page.waitForTimeout(500);
    await expect(sheet).toBeHidden();
  }

  await touch(page, held);
  await expect(sheet).toBeVisible();
});

test("a tap that closes a list's display options does not open an activity", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Options menu") });
  for (const amount of [201, 202, 203]) await deposit(page, account.id, amount, "USD");
  await gotoAppPath(page, "/activities");
  const rows = page.locator('[data-slot="phone-list-row"]').filter({ visible: true });
  await expect(rows.nth(2)).toBeVisible();
  const row = await centre(rows.nth(2));

  const options = page.getByRole("button", { name: "Display Options", exact: true });
  await options.filter({ visible: true }).click();
  const menu = page.locator('[data-slot="popover-content"]');
  await expect(menu).toBeVisible();
  await page.waitForTimeout(300);
  await touch(page, { x: 30, y: row.y });
  await expect(menu).toBeHidden();
  await page.waitForTimeout(500);
  await expect(activitySheet(page, "Update Activity")).toBeHidden();
});

test("holding a row anywhere drags it in the reorder dialog, and a swipe scrolls", async ({
  page,
}) => {
  await completeOnboardingIfNeeded(page);
  for (let index = 0; index < 18; index++) {
    await createAccount(page, { name: uniqueName(`Reorder ${index}`) });
  }
  await gotoAppPath(page, "/dashboard?tab=investments");
  const options = page
    .getByRole("button", { name: "Group and sort accounts", exact: true })
    .filter({ visible: true });
  await options.click();
  await page.getByRole("button", { name: "None", exact: true }).click();
  const reorder = page.getByRole("button", { name: "Reorder accounts…", exact: true });
  if (!(await reorder.isVisible())) await options.click();
  await reorder.click();

  const dialog = page.getByRole("dialog", { name: "Reorder accounts", exact: true });
  const list = dialog.getByRole("list");
  const rows = list.getByRole("listitem");
  await expect(rows.nth(4)).toBeVisible();
  await page.waitForTimeout(500);
  const names = () => rows.allInnerTexts();
  const before = await names();
  const scrollTop = () => list.evaluate((element) => element.scrollTop);
  const name = async (index: number) => centre(rows.nth(index).locator("bdi"));

  await touch(page, await name(1), { holdMs: 700, to: await name(4) });
  await expect.poll(names).not.toEqual(before);
  const after = await names();
  expect(after.indexOf(before[1])).toBeGreaterThanOrEqual(3);
  expect(await scrollTop()).toBe(0);

  await page.waitForTimeout(500);
  await touch(page, await name(5), { to: await name(1) });
  await expect.poll(scrollTop).toBeGreaterThan(40);
  expect(await names()).toEqual(after);

  // Let go below the list, over the buttons: the row doesn't stay marked as held.
  await page.waitForTimeout(500);
  const row = rows.filter({ hasText: after[6].trim() });
  const cancel = await centre(dialog.getByRole("button", { name: "Cancel", exact: true }));
  await touch(page, await centre(row.locator("bdi")), { holdMs: 700, to: cancel });
  await expect.poll(names).not.toEqual(after);
  await expect(row).not.toHaveClass(/shadow-md/);
});
