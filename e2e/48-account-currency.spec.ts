import { expect, test, type Locator, type Page, type Response, type Route } from "./fixtures";
import { api, createAccount, createActivity, uniqueName } from "./api";
import { BASE_URL, gotoAppPath } from "./helpers";

// NumberFlow renders each digit separately in its shadow tree.
async function expectGain(container: Locator, expected: string) {
  const gain = container.locator("number-flow-react").first();
  await expect.poll(async () => (await gain.ariaSnapshot()).replace(/\s/g, "")).toContain(expected);
}

async function fundedAccount(page: Page) {
  const account = await createAccount(page, { name: uniqueName("Native return"), currency: "EUR" });
  await createActivity(page, {
    accountId: account.id,
    activityDate: "2024-01-02T15:00:00Z",
    activityType: "DEPOSIT",
    currency: "EUR",
    amount: 1000,
  });
  await createActivity(page, {
    accountId: account.id,
    activityDate: "2024-01-05T15:00:00Z",
    activityType: "INTEREST",
    currency: "EUR",
    amount: 25,
  });
  // Wait for the background calculation before testing the first page load.
  const endpoint = BASE_URL + "/api/v1/performance/summary";
  const scope = { itemType: "account", itemId: account.id, profile: "summary" };
  await expect
    .poll(async () => {
      const response = await page.request.post(endpoint, {
        data: { ...scope, reportingCurrency: "account" },
      });
      return response.ok() ? (await response.json()).summary.amount : null;
    })
    .toBe(25);
  return { account, endpoint, scope };
}

test("account gain and lifetime summary use the account currency", async ({ page }) => {
  const { account, endpoint, scope } = await fundedAccount(page);
  const { baseCurrency } = await api<{ baseCurrency: string }>(page, "GET", "/settings");
  const portfolio = await page.request.post(endpoint, { data: scope });
  expect(portfolio.ok()).toBeTruthy();
  expect((await portfolio.json()).scope.currency).toBe(baseCurrency);

  for (const direction of ["ltr", "rtl"]) {
    const performance = (endpoint: string) =>
      page.waitForResponse(
        (r) =>
          r.url().endsWith("/performance/" + endpoint) &&
          r.request().method() === "POST" &&
          r.request().postDataJSON().itemId === account.id,
      );
    const history = performance("history");
    const summary = performance("summary");
    await gotoAppPath(page, `/accounts/${account.id}?dir=${direction}`);
    for (const response of await Promise.all([history, summary])) {
      expect(response.ok()).toBeTruthy();
      expect(response.request().postDataJSON().reportingCurrency).toBe("account");
      expect((await response.json()).scope.currency).toBe("EUR");
    }
    const row = page.getByTestId("account-gain-row");
    const lifetime = page.getByText("All-time Return", { exact: true }).locator("..");
    await expectGain(lifetime, "€25.00");
    // A bounded gain must never appear as lifetime gain while ALL loads.
    const pending = Promise.withResolvers<Route>();
    await page.route("**/api/v1/performance/history", pending.resolve, { times: 1 });
    await page.getByRole("button", { name: "ALL", exact: true }).click();
    const route = await pending.promise;
    await expect(row.getByText("N/A", { exact: true })).toHaveCount(2);
    await expect(lifetime).toContainText("N/A");
    await expect(page.getByText("Net Contribution", { exact: true }).locator("..")).toContainText(
      "N/A",
    );
    await route.continue();
    await expectGain(row, "+25.00");
  }
});

test("editing a foreign deposit keeps the last gain until recalculation completes", async ({
  page,
}) => {
  const { account } = await fundedAccount(page);
  await gotoAppPath(page, `/accounts/${account.id}`);
  await page.getByRole("button", { name: "ALL", exact: true }).click();
  const row = page.getByTestId("account-gain-row");
  await expectGain(row, "+25.00");
  await page.getByRole("button", { name: "Activities", exact: true }).click();
  const deposit = page.locator("tbody tr").filter({ hasText: "Deposit" }).first();
  await deposit.getByRole("button", { name: "Open", exact: true }).press("Enter");
  const edit = page.getByRole("menuitem", { name: "Edit", exact: true });
  await expect(edit).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await edit.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Update Activity" });
  await dialog.getByTestId("amount-input").fill("1100");

  const history = (r: Response) =>
    r.url().endsWith("/performance/history") && r.request().postDataJSON()?.itemId === account.id;
  const first = page.waitForResponse(history);
  const refreshed = page.waitForResponse((r) => history(r) && r.ok());
  const original = await row.elementHandle();
  await dialog.getByRole("button", { name: "Update", exact: true }).click();
  const [response] = await Promise.all([first, refreshed]);
  // On fast machines the projection can finish before the first refetch.
  if (!response.ok()) {
    expect(response.status()).toBe(409);
    expect((await response.json()).errorCode).toBe("ACCOUNT_PERFORMANCE_PENDING");
  }
  await expect(dialog).not.toBeVisible();
  expect(await original.evaluate((node) => node.isConnected)).toBe(true);
  await expectGain(row, "+25.00");
  const net = page.getByText("Net Contribution", { exact: true }).locator("..");
  await expect(net).toContainText("1,100");
});
