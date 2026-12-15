import { expect, test } from "./fixtures";
import { createAccount, createActivity, uniqueName } from "./api";
import { gotoAppPath } from "./helpers";

test("account gain and lifetime summary use the account currency", async ({ page }) => {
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
    await expect(row).toBeVisible();
  }
});
