import { expect, test } from "../fixtures";

// Windows at 150%: scrollbars take up space, and widths land on fractions of a
// pixel. Playwright's own deviceScaleFactor does not lay out that way.
test.use({
  launchOptions: {
    ignoreDefaultArgs: ["--hide-scrollbars"],
    args: [
      "--force-device-scale-factor=1.5",
      "--window-size=1300,1400",
      "--disable-features=OverlayScrollbar,FluentOverlayScrollbar",
    ],
  },
});

test("flow keeps one size when scrollbars take up space", async ({ browser }) => {
  // A page of its own: the scale above only applies without an emulated viewport.
  const page = await browser.newPage({ viewport: null, deviceScaleFactor: undefined });
  await page.goto("/e2e/net-worth/?scenario=showcase&language=en&locale=en-US");
  const card = page.getByRole("main", { name: "Net worth card" });
  await card.getByRole("button", { name: "Show flow" }).click();
  await expect(card.locator("svg.recharts-surface")).toBeVisible();

  const result = await card.locator(".recharts-responsive-container").evaluate(async (chart) => {
    const nextFrame = () => new Promise((resolve) => requestAnimationFrame(resolve));
    const probe = document.createElement("div");
    probe.style.cssText = "position:absolute;width:100px;height:100px;overflow:scroll";
    document.body.append(probe);
    const scrollbarWidth = probe.offsetWidth - probe.clientWidth;
    probe.remove();

    const flow = chart.parentElement!.parentElement!;
    const resizing: number[] = [];
    for (let width = 850; width < 851; width += 0.125) {
      flow.style.width = `${width}px`;
      for (let frame = 0; frame < 10; frame++) await nextFrame();
      const sizes = new Set<string>();
      for (let frame = 0; frame < 10; frame++) {
        await nextFrame();
        const svg = chart.querySelector("svg.recharts-surface")!;
        sizes.add(`${svg.getAttribute("width")}x${svg.getAttribute("height")}`);
      }
      if (sizes.size > 1) resizing.push(width);
    }
    return { scrollbarWidth, scale: devicePixelRatio, resizing };
  });

  // Without these two the diagram never resizes, so the test would prove nothing.
  expect(result.scrollbarWidth).toBeGreaterThan(0);
  expect(result.scale).toBe(1.5);
  expect(result.resizing).toEqual([]);
  await page.close();
});
