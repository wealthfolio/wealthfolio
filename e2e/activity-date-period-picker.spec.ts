import { expect, test } from "./fixtures";
import { gotoAppPath } from "./helpers";

for (const direction of ["ltr", "rtl"] as const) {
  test(`Activities edits whole periods in the same date popup in ${direction}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await gotoAppPath(page, `/activities?tab=investments&dir=${direction}`);
    await expect(page.locator("html")).toHaveAttribute("dir", direction);

    const dateFilter = page
      .locator('button[data-slot="popover-trigger"]')
      .filter({ hasText: /^Date/ });
    await dateFilter.click();
    const dialog = page
      .getByRole("dialog")
      .filter({ has: page.getByRole("tablist", { name: "Select dates" }) });
    const start = dialog.getByRole("textbox", { name: "Start date" });
    const end = dialog.getByRole("textbox", { name: "End date" });
    const apply = dialog.getByRole("button", { name: "Apply", exact: true });
    const month = dialog.getByRole("tab", { name: "Month", exact: true });
    const custom = dialog.getByRole("tab", { name: "Custom" });
    await expect(custom).toHaveAttribute("aria-selected", "true");
    await expect(dialog.getByRole("button", { name: "All Time" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await start.fill("٢٠٢٥-١٢-٠١");
    const december = dialog
      .getByRole("button", { name: "December 2025 Choose month" })
      .getByText("December", {
        exact: true,
      });
    await expect(december).toBeVisible();
    expect(
      await december.evaluate((label) => label.scrollWidth - label.clientWidth),
    ).toBeLessThanOrEqual(1);

    await start.fill("٢٠٢٥-٠٣-٠١");
    await end.fill("٢٠٢٥-٠٣-٣١");
    await expect(apply).toBeEnabled();
    await dialog.evaluate(async (element) =>
      Promise.allSettled(element.getAnimations().map((animation) => animation.finished)),
    );
    const before = await dialog.boundingBox();
    const calendarBottom = await dialog
      .getByRole("grid")
      .evaluateAll((grids) =>
        Math.max(...grids.map((grid) => grid.getBoundingClientRect().bottom)),
      );
    const footerTop = await apply
      .locator("..")
      .evaluate((footer) => footer.getBoundingClientRect().top);
    expect(footerTop - calendarBottom).toBeLessThanOrEqual(13);

    await month.click();
    await expect(dialog.getByRole("button", { name: "March 2025" })).toBeVisible();
    await expect(start).toBeHidden();
    await expect(end).toBeHidden();
    await expect(dialog.getByRole("button", { name: "Last 7 days" })).toBeVisible();
    const after = await dialog.boundingBox();
    if (!before || !after) throw new Error("Expected to measure the popup in both tabs");
    expect(before.width).toBeLessThanOrEqual(524);
    expect(Math.abs(after.width - before.width)).toBeLessThanOrEqual(1);

    await dialog.getByRole("button", { name: "April 2025" }).click();
    await expect(custom).toHaveAttribute("aria-selected", "true");
    await expect(start).not.toHaveValue("");
    await expect(end).not.toHaveValue("");
    await expect(dialog.getByRole("grid")).toHaveCount(2);
    await expect(dateFilter).toHaveText("Date");
    await apply.click();
    await expect(dialog).toHaveCount(0);
    await expect(dateFilter).toContainText(/Apr/);
  });
}
