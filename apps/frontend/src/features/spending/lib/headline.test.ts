import { describe, expect, it, vi } from "vitest";

import { buildHeadline } from "./headline";

describe("buildHeadline", () => {
  it("uses translated copy for empty periods", () => {
    const t = vi.fn((key: string) =>
      key === "spending:whatChanged.headlineNoActivity"
        ? "この期間に記録された支出はありません。"
        : key,
    );

    const headline = buildHeadline({
      periodState: { kind: "no_activity_either_side" },
      movers: [],
      currentTotal: 0,
      priorTotal: 0,
      priorLabel: "前回",
      metaLabel: "",
      t,
    });

    expect(headline.fragments).toEqual([
      { type: "text", text: "この期間に記録された支出はありません。" },
    ]);
  });

  it("removes date-abbreviation punctuation before the translated comparison suffix", () => {
    const t = vi.fn((key: string, options?: Record<string, unknown>) => {
      if (key === "spending:whatChanged.headlineLeadPrefix") return "You spent ";
      if (key === "spending:whatChanged.headlineMoreSuffix") {
        return ` more than ${String(options?.priorLabel)}.`;
      }
      return key;
    });

    const headline = buildHeadline({
      periodState: { kind: "valid_comparison" },
      movers: [],
      currentTotal: 200,
      priorTotal: 100,
      priorLabel: "juil.",
      metaLabel: "",
      t,
    });

    expect(headline.fragments).toContainEqual({ type: "text", text: " more than juil." });
  });

  it("names what rose as the driver of a rise, not a larger drop", () => {
    const mover = (id: string, delta: number, shareOfMovement: number) => ({
      id,
      name: id,
      kind: "valid" as const,
      current: 1000 + delta,
      prior: 1000,
      delta,
      absDelta: Math.abs(delta),
      pct: delta / 10,
      showPct: true,
      shareOfMovement,
      shareOfNetChange: null,
      shareOfSpend: null,
      rankValue: Math.abs(delta),
    });
    const headline = buildHeadline({
      periodState: { kind: "valid_comparison" },
      movers: [mover("Travel", -300, 0.43), mover("Home", 250, 0.36), mover("Food", 150, 0.21)],
      currentTotal: 3100,
      priorTotal: 3000,
      priorLabel: "October",
      metaLabel: "",
      t: (key) => key,
    });
    expect(
      headline.fragments.flatMap((part) =>
        part.type === "mover" ? [[part.descriptor.name, part.tone]] : [],
      ),
    ).toEqual([
      ["Home", "up"],
      ["Travel", "down"],
    ]);
  });
});
