import { render } from "@/test/render";
import { DonutChart } from "@wealthfolio/ui";
import { cloneElement, type ReactElement } from "react";
import { describe, expect, it, vi } from "vitest";

const WIDTH = 300;
const HEIGHT = 160;

// jsdom has no layout, so the chart gets its size here.
vi.mock("recharts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("recharts")>()),
  ResponsiveContainer: ({
    children,
  }: {
    children: ReactElement<{ width?: number; height?: number }>;
  }) => cloneElement(children, { width: WIDTH, height: HEIGHT }),
}));

/** The angles a slice's outline spans, in degrees, from 180 (left) to 0 (right). */
function sliceAngles(path: Element): { start: number; end: number } {
  const angles = [...(path.getAttribute("d") ?? "").matchAll(/([MLA])([^MLAZ]+)/g)].map(
    ([, , args]) => {
      const [x, y] = args
        .trim()
        .split(/[\s,]+/)
        .map(Number)
        .slice(-2);
      return (Math.atan2(HEIGHT * 0.8 - y, x - WIDTH / 2) * 180) / Math.PI;
    },
  );
  return { start: Math.max(...angles), end: Math.min(...angles) };
}

interface Arc {
  startAngle: number;
  endAngle: number;
}

function renderPaths(values: number[], arc?: Arc): Element[] {
  const data = values.map((value, i) => ({ name: `Slice ${i}`, value, currency: "USD" }));
  const { container } = render(<DonutChart data={data} activeIndex={0} {...arc} />);
  // The first path of a sector is the slice; an active one draws its ring after it.
  return [...container.querySelectorAll(".recharts-pie-sector")]
    .map((sector) => sector.querySelector("path"))
    .filter((path) => path !== null);
}

function renderSlices(values: number[], arc?: Arc) {
  return renderPaths(values, arc).map(sliceAngles);
}

describe("DonutChart slices", () => {
  const sectors = [55.52, 18, 6, 4, 3.5, 3, 2.8, 2.2, 1.9, 1.5, 1.2, 0.38];

  it("draws a slice worth more than half as more than half of the arc", () => {
    const [largest] = renderSlices(sectors);
    expect(largest.start - largest.end).toBeGreaterThan(90);
  });

  it("splits neighbouring slices at their true share, however many there are", () => {
    const slices = renderSlices(sectors);
    expect(slices).toHaveLength(sectors.length);
    const total = sectors.reduce((sum, value) => sum + value, 0);
    let share = 0;
    for (let i = 0; i < slices.length - 1; i++) {
      share += sectors[i] / total;
      const boundary = 180 * (1 - share);
      expect(slices[i].end).toBeGreaterThan(boundary);
      expect(slices[i + 1].start).toBeLessThan(boundary);
      expect(slices[i].end - slices[i + 1].start).toBeLessThanOrEqual(4.01);
    }
  });

  it("keeps a sliver visible and the ends of the arc flat", () => {
    const slices = renderSlices([99.9, 0.1]);
    expect(slices[0].start).toBeCloseTo(180, 1);
    expect(slices[1].end).toBeCloseTo(0, 1);
    expect(slices[1].start - slices[1].end).toBeGreaterThan(0.1);
  });

  // Recharts draws an arc of more than 360 degrees as one full circle.
  it("draws a single slice of an arc past 360 degrees as a closed circle", () => {
    const outline = (endAngle: number) => {
      const [path] = renderPaths([100], { startAngle: 90, endAngle });
      return path.getAttribute("d");
    };
    expect(outline(-360)).toBe(outline(-270));
  });

  it("leaves a gap where a full circle closes", () => {
    const [right, , left] = renderSlices([25, 50, 25], { startAngle: 90, endAngle: -270 });
    expect(right.start).toBeCloseTo(88, 1);
    expect(left.end).toBeCloseTo(92, 1);
  });

  it("fills the whole arc when one slice is all there is", () => {
    for (const values of [[100], [0, 100, 0]]) {
      const drawn = renderSlices(values);
      expect(drawn).toHaveLength(1);
      expect(drawn[0].start).toBeCloseTo(180, 1);
      expect(drawn[0].end).toBeCloseTo(0, 1);
    }
  });
});
