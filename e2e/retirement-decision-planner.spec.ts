import { expect, test } from "./fixtures";
import { uniqueName } from "./api";
import { BASE_URL, gotoAppPath } from "./helpers";

// Retires at a set age, so retirement starts at 55 whatever the accounts earlier specs
// left behind are worth.
const plan = {
  version: "v3",
  currency: "USD",
  personal: { currentAge: 34, targetRetirementAge: 55, planningHorizonAge: 90 },
  expenses: {
    items: [{ id: "living", label: "Living", monthlyAmount: 5600, inflationRate: 0.025 }],
  },
  incomeStreams: [],
  investment: {
    preRetirementAnnualReturn: 0.0577,
    retirementAnnualReturn: 0.0337,
    annualInvestmentFeeRate: 0.006,
    annualVolatility: 0.12,
    inflationRate: 0.02,
    monthlyContribution: 4200,
    contributionGrowthRate: 0.02,
  },
};

test("a retirement proposal is compared, tested on market paths, replayed and applied once", async ({
  page,
}) => {
  test.setTimeout(120000);
  const api = `${BASE_URL}/api/v1`;
  const state = await (
    await page.request.post(`${api}/profiles/get_profile_state`, { data: {} })
  ).json();
  const session =
    state.session ??
    (await (
      await page.request.post(`${api}/profiles/unlock_profile`, {
        data: { profileId: state.profiles[0].id },
      })
    ).json());
  const headers = { "x-wf-profile-scope": session.scopeId };
  const created = await page.request.post(`${api}/goals`, {
    headers,
    data: { goalType: "retirement", title: uniqueName("Decision planner flow") },
  });
  expect(created.ok(), await created.text()).toBeTruthy();
  const goal = await created.json();
  const storedPlan = async () =>
    (await page.request.get(`${api}/goals/${goal.id}/plan`, { headers })).json();
  const posted = (route: string) =>
    page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        new URL(response.url()).pathname.endsWith(`/goals/${goal.id}/retirement/${route}`),
    );
  try {
    const savedPlan = await page.request.post(`${api}/goals/plan`, {
      headers,
      data: {
        goalId: goal.id,
        planKind: "retirement",
        plannerMode: "traditional",
        settingsJson: JSON.stringify(plan),
      },
    });
    expect(savedPlan.ok(), await savedPlan.text()).toBeTruthy();
    const before = await storedPlan();

    await gotoAppPath(page, `/goals/${goal.id}`);
    await page.getByRole("button", { name: "What If" }).filter({ visible: true }).click();
    await expect(page.getByRole("heading", { name: "Try a change" })).toBeVisible();
    const apply = page.getByRole("button", { name: "Review and apply" });
    await expect(apply).toBeDisabled();

    // Two years later, from the keyboard.
    const compared = posted("compare");
    const age = page.getByRole("slider", { name: "Retirement age" });
    await age.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await expect(age).toHaveValue("57");
    expect((await compared).ok()).toBeTruthy();
    await expect(page.getByText("Retirement starts at age 57 instead of 55.")).toBeVisible();
    await expect(apply).toBeEnabled();

    // Both plans on the same market paths, then one of those paths year by year.
    const tested = posted("compare/market-risk");
    await page.getByRole("button", { name: "Run market test" }).click();
    const risk = await (await tested).json();
    expect(risk.saved.paths).toBe(5000);
    expect(risk.proposal.onTime).toBe(5000);
    await expect(page.getByRole("rowheader", { name: "Pays every bill" })).toBeVisible();
    const replayed = posted("compare/market-path");
    await page.getByRole("button", { name: "See one path" }).click();
    const path = await (await replayed).json();
    expect(path.saved).toHaveLength(57);
    expect(path.proposal.find((year: { retired: boolean }) => year.retired).age).toBe(57);
    await expect(page.getByRole("spinbutton", { name: "Path" })).toBeVisible();
    await expect(
      page.getByRole("rowheader", { name: "Left at the end", exact: true }),
    ).toBeVisible();

    // Nothing has been written so far.
    expect((await storedPlan()).version).toBe(before.version);

    // Review, then apply: one write, with the reviewed age.
    await apply.click();
    const review = page.getByRole("alertdialog");
    await expect(review.getByRole("row", { name: /Retirement age/ })).toContainText("57");
    const applied = posted("apply");
    await review.getByRole("button", { name: "Apply to plan" }).click();
    const appliedRequest = (await applied).request().postDataJSON();
    await expect(
      page.getByText("Change a value to compare a proposal with the saved plan."),
    ).toBeVisible();
    const after = await storedPlan();
    expect(after.version).toBe(before.version + 1);
    expect(JSON.parse(after.settingsJson).personal.targetRetirementAge).toBe(57);
    await expect(age).toHaveValue("57");

    // The same reviewed request again was made from the revision before: refused,
    // and nothing written.
    const stale = await page.request.post(`${api}/goals/${goal.id}/retirement/apply`, {
      headers,
      data: appliedRequest,
    });
    expect(stale.status()).toBe(400);
    expect((await stale.json()).errorCode).toBe("GOAL_PLAN_CHANGED");
    expect((await storedPlan()).version).toBe(after.version);
  } finally {
    await page.request.delete(`${api}/goals/${goal.id}`, { headers });
  }
});
