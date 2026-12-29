import { api, createAccount, createActivity, deposit, uniqueName } from "./api";
import { expect, test, type Page } from "./fixtures";
import { completeOnboardingIfNeeded, gotoAppPath } from "./helpers";
import { PHONE } from "./phone";

test.use(PHONE);

/** Swipes to the next view, and returns the heights the page header had on the way. */
async function swipe(page: Page, to: "left" | "right") {
  const heights = page.evaluate(async () => {
    const seen = new Set<string>();
    const end = performance.now() + 1500;
    while (performance.now() < end) {
      const header = [...document.querySelectorAll<HTMLElement>("[data-ptr-content] > div")].find(
        (element) => element.style.getPropertyValue("--page-header-height"),
      );
      seen.add(header?.style.getPropertyValue("--page-header-height") ?? "none");
      await new Promise(requestAnimationFrame);
    }
    return [...seen];
  });
  const cdp = await page.context().newCDPSession(page);
  const [from, step] = to === "left" ? [330, -28] : [60, 28];
  const touch = (type: "touchStart" | "touchMove" | "touchEnd", x?: number) =>
    cdp.send("Input.dispatchTouchEvent", {
      type,
      touchPoints: x === undefined ? [] : [{ x, y: 600 }],
    });
  await touch("touchStart", from);
  for (let index = 1; index <= 10; index++) {
    await touch("touchMove", from + step * index);
    await page.waitForTimeout(16);
  }
  await touch("touchEnd");
  await cdp.detach();
  return heights;
}

test("the header keeps its height while Holdings is swiped between its views", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Swipe") });
  await deposit(page, account.id, 1000, "USD");
  await createActivity(page, {
    accountId: account.id,
    activityType: "BUY",
    activityDate: new Date().toISOString(),
    currency: "USD",
    quantity: 2,
    unitPrice: 10,
    asset: { symbol: "SWIPEHOLD" },
  });
  for (const [kind, name] of [
    ["vehicle", "Swipe car"],
    ["liability", "Swipe loan"],
  ]) {
    await api(page, "POST", "/alternative-assets", {
      kind,
      name: uniqueName(name),
      currency: "USD",
      currentValue: "5000",
      valueDate: "2026-01-02",
    });
  }
  await gotoAppPath(page, "/holdings");
  const actions = page.getByRole("button", { name: /^(Open actions|More options)$/ });
  await expect(page.getByPlaceholder(/Search/).filter({ visible: true })).toBeVisible();

  /** The size and place of the round buttons at the top of the view on screen. */
  const buttons = async () => {
    const menu = await actions.filter({ visible: true }).all();
    for (const button of menu) {
      const box = await button.boundingBox();
      if (!box || box.x < 0 || box.x > 390) continue;
      const sizes = await button.evaluate((element) =>
        [...element.parentElement!.querySelectorAll("button")].map((each) => {
          const { width, height } = each.getBoundingClientRect();
          return `${width}x${height}`;
        }),
      );
      return { sizes: [...new Set(sizes)], menu: { x: Math.round(box.x), y: Math.round(box.y) } };
    }
    throw new Error("no menu button on screen");
  };
  const onInvestments = await buttons();
  expect(onInvestments.sizes).toEqual(["44x44"]);

  const heights = new Set<string>();
  for (const [to, tab] of [
    ["left", "assets"],
    ["left", "liabilities"],
    ["right", "assets"],
    ["right", "investments"],
  ] as const) {
    for (const height of await swipe(page, to)) heights.add(height);
    await expect(page).toHaveURL(new RegExp(`tab=${tab}`));
    await expect(actions.filter({ visible: true }).first()).toBeInViewport({ ratio: 1 });
    // Every view's buttons have one size, and its menu one place.
    await expect.poll(buttons).toEqual(onInvestments);
  }
  expect([...heights]).toHaveLength(1);
});

test("the Insights header keeps its height too, and its two buttons match", async ({ page }) => {
  await completeOnboardingIfNeeded(page);
  const account = await createAccount(page, { name: uniqueName("Insights swipe") });
  await deposit(page, account.id, 1000, "USD");
  await gotoAppPath(page, "/insights?tab=overview");
  const customize = page.getByRole("button", { name: "Customize", exact: true });
  await expect(customize).toBeVisible();
  const sizes = await customize.evaluate((button) =>
    [...button.parentElement!.querySelectorAll("button")].map((each) => {
      const { width, height } = each.getBoundingClientRect();
      return `${width}x${height}`;
    }),
  );
  expect(sizes).toEqual(["36x36", "36x36"]);
  const place = await customize.boundingBox();

  const heights = new Set<string>();
  for (const height of await swipe(page, "left")) heights.add(height);
  await expect(page).toHaveURL(/tab=performance/);
  // Performance's own top button matches them, in the same place.
  const addChart = page.getByRole("button", { name: "Add chart", exact: true });
  await expect.poll(() => addChart.boundingBox()).toEqual(place);
  for (const height of await swipe(page, "right")) heights.add(height);
  await expect(page).toHaveURL(/tab=overview/);
  expect([...heights]).toHaveLength(1);
});
