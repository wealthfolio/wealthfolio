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
      .filter({ has: page.getByRole("textbox", { name: "Start date" }) });
    const start = dialog.getByRole("textbox", { name: "Start date" });
    const end = dialog.getByRole("textbox", { name: "End date" });
    const apply = dialog.getByRole("button", { name: "Apply", exact: true });
    const periodToggle = dialog.getByRole("button", { name: "Month or year" });
    await expect(dialog.getByRole("button", { name: "All Time" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await start.fill("٢٠٢٥-٠٣-٠١");
    await end.fill("٢٠٢٥-٠٣-٣١");
    await expect(apply).toBeEnabled();
    await dialog.evaluate(async (element) =>
      Promise.allSettled(element.getAnimations().map((animation) => animation.finished)),
    );
    const before = await dialog.boundingBox();
    const footerBefore = await apply.boundingBox();
    const calendarBottom = await dialog
      .getByRole("grid")
      .evaluateAll((grids) =>
        Math.max(...grids.map((grid) => grid.getBoundingClientRect().bottom)),
      );
    const footerTop = await apply
      .locator("..")
      .evaluate((footer) => footer.getBoundingClientRect().top);
    expect(footerTop - calendarBottom).toBeLessThanOrEqual(13);

    await periodToggle.click();
    await expect(dialog.getByRole("button", { name: "March 2025" })).toBeVisible();
    await expect(start).toBeVisible();
    await expect(end).toBeVisible();
    const after = await dialog.boundingBox();
    const footerAfter = await apply.boundingBox();
    if (!before || !after || !footerBefore || !footerAfter) {
      throw new Error("Expected to measure the popup and Apply button in both modes");
    }
    expect(before.width).toBeLessThanOrEqual(492);
    expect(Math.abs(after.width - before.width)).toBeLessThanOrEqual(1);
    expect(Math.abs(after.height - before.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(footerAfter.y - footerBefore.y)).toBeLessThanOrEqual(1);

    await dialog.getByRole("button", { name: "April 2025" }).click();
    await expect(dialog.getByRole("grid")).toHaveCount(2);
    await expect(dateFilter).toHaveText("Date");
    await apply.click();
    await expect(dialog).toHaveCount(0);
    await expect(dateFilter).toContainText(/Apr/);
  });
}
