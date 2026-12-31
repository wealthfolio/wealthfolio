import { expect, test } from "./fixtures";
import {
  api,
  createAccount,
  restoreSpendingSettings,
  uniqueName,
  useSpendingAccounts,
} from "./api";
import { gotoAppPath } from "./helpers";

for (const activityType of ["WITHDRAWAL", "TRANSFER_OUT"]) {
  test(`count a cash ${activityType} as savings and restore automatic reporting`, async ({
    page,
  }) => {
    const mobile = activityType === "TRANSFER_OUT";
    if (mobile) await page.setViewportSize({ width: 390, height: 844 });
    // Compare native cash movement and report totals in the same currency.
    const { baseCurrency: currency } = await api<{ baseCurrency: string }>(
      page,
      "GET",
      "/settings",
    );
    const bank = await createAccount(page, {
      name: uniqueName("Chequing"),
      accountType: "CASH",
      currency,
    });
    const previous = await useSpendingAccounts(page, [bank.id]);
    try {
      const period = new Date().toISOString().slice(0, 7);
      const activityDate = period + "-15T12:00:00Z";
      const range = { startDate: period + "-14T00:00:00Z", endDate: period + "-16T23:59:59Z" };
      const report = () => api(page, "POST", "/spending/report", range);
      const { id } = await api<{ id: string }>(page, "POST", "/activities", {
        accountId: bank.id,
        activityType,
        activityDate,
        currency,
        amount: "125.51",
        notes: uniqueName("Transfer to savings"),
        ...(mobile ? { metadata: JSON.stringify({ flow: { is_external: true } }) } : {}),
      });
      const rows = async () =>
        (
          await api<
            {
              accountId: string;
              metadata?: { flow?: unknown };
              amount: string;
              cashFlowBucket: string;
              netAmount: number;
              visibleSpendingAmount: number;
            }[]
          >(page, "GET", "/spending/cash-activities")
        ).filter((r) => r.accountId === bank.id);
      const [before] = await rows();
      expect(before).toMatchObject({
        id,
        activityType,
        cashFlowBucket: "spending",
        netAmount: -125.51,
        visibleSpendingAmount: 125.51,
      });
      if (mobile) expect(before.metadata?.flow).toMatchObject({ is_external: true });
      await gotoAppPath(page, `/activities?tab=spending&dir=${mobile ? "rtl" : "ltr"}`);
      const chooseSaving = async () => {
        await page.getByRole("button", { name: "Assign category", exact: true }).click();
        await page.getByText("Count as savings", { exact: true }).click();
        await page.getByText("Emergency Fund", { exact: true }).click();
      };
      await chooseSaving();
      const assigned = page.getByRole("button", { name: "Change category (Emergency Fund)" });
      await expect(assigned).toBeVisible();
      await page.reload();
      await expect(assigned).toBeVisible();
      const original = { id, activityType, amount: before.amount, netAmount: -125.51 };
      expect(await rows()).toMatchObject([
        {
          ...original,
          cashFlowBucket: "saving",
          visibleSpendingAmount: 0,
          assignments: [{ taxonomyId: "savings_categories", categoryId: "cat_savings_emergency" }],
        },
      ]);
      expect(await report()).toMatchObject({
        current: { saved: 125.51, outflow: 0, income: 0, net: -125.51 },
      });
      expect(await api(page, "POST", "/spending/insight", range)).toMatchObject({
        headline: { saved: 125.51, spent: 0, income: 0 },
      });
      expect(await api(page, "GET", `/spending/budget/snapshot?periodKey=${period}`)).toMatchObject(
        { computed: { totals: { savingsActual: 125.51, spendingActual: 0, incomeActual: 0 } } },
      );
      await assigned.click();
      await page.getByText("Use automatic classification", { exact: true }).click();
      await expect(
        page.getByRole("button", { name: "Assign category", exact: true }),
      ).toBeVisible();
      const restored = await rows();
      expect(restored).toMatchObject([
        { ...original, cashFlowBucket: "spending", visibleSpendingAmount: 125.51 },
      ]);
      expect(restored[0].metadata?.flow).toEqual(before.metadata?.flow);
      expect(await report()).toMatchObject({
        current: { saved: 0, outflow: 125.51, income: 0, net: -125.51 },
      });

      if (activityType === "TRANSFER_OUT") {
        // A later match on a tracked card supersedes the one-sided choice.
        await chooseSaving();
        await expect(assigned).toBeVisible();
        const card = await createAccount(page, {
          name: uniqueName("Card"),
          accountType: "CREDIT_CARD",
          currency,
        });
        await useSpendingAccounts(page, [bank.id, card.id]);
        const incoming = await api<{ id: string }>(page, "POST", "/activities", {
          accountId: card.id,
          activityType: "TRANSFER_IN",
          activityDate,
          currency,
          amount: "125.51",
        });
        await api(page, "POST", "/activities/link", { activityAId: id, activityBId: incoming.id });
        expect(await rows()).toMatchObject([
          { ...original, cashFlowBucket: "neutral", visibleSpendingAmount: 0 },
        ]);
        expect(await report()).toMatchObject({
          current: { saved: 0, outflow: 0, income: 0, net: 0 },
        });
      }
    } finally {
      await restoreSpendingSettings(page, previous);
    }
  });
}
