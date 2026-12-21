import { expect, test } from "@playwright/test";

// Recharts breaks a label at its spaces and cuts whatever leaves the chart, and the
// space for labels is sized from their length, so only a browser shows a misfit.
for (const { locale, dir } of [
  { locale: "en-US", dir: "ltr" },
  { locale: "de-DE", dir: "ltr" },
  { locale: "ar-EG", dir: "rtl" },
  { locale: "ar-AE", dir: "rtl" },
]) {
  for (const scale of ["1", "1e4", "1e6", "3e13"]) {
    test(`chart labels fit on one line in ${locale} at ${scale} times the returns`, async ({
      page,
    }) => {
      for (const width of [390, 1280]) {
        await page.setViewportSize({ width, height: 700 });
        await page.goto(
          `/e2e/design-system/?chart&scale=${scale}&locale=${locale}&dir=${dir}${width < 768 ? "&compact" : ""}`,
        );
        const labels = page.locator(".recharts-yAxis-tick-labels text");
        await expect(labels.first()).toBeVisible();
        if (width >= 768) await expect(page.locator("svg text.font-semibold")).toBeVisible();

        const misfits = await page.evaluate(() => {
          const chart = document.querySelector("svg.recharts-surface")!.getBoundingClientRect();
          return [
            ...document.querySelectorAll<SVGTextElement>(
              ".recharts-yAxis-tick-labels text, svg text.font-semibold",
            ),
          ]
            .filter((label) => {
              const box = label.getBoundingClientRect();
              const isCut = box.left < chart.left - 1 || box.right > chart.right + 1;
              return isCut || label.querySelectorAll("tspan").length > 1;
            })
            .map((label) => label.textContent);
        });
        expect(misfits, `${width}px`).toEqual([]);
      }
    });
  }
}
