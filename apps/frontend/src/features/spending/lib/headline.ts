/**
 * Headline composition for the "What changed" view.
 *
 * `buildHeadline` is the only place that decides what the narrative says.
 * It reads period state + per-category descriptors and emits a structured
 * model. Components render the fragments — they don't decide content.
 */

import {
  MIN_DRIVER_CONCENTRATION,
  type ChangeDescriptor,
  type PeriodState,
} from "./change-descriptor";

type HeadlineTranslator = (key: string, options?: Record<string, unknown>) => string;

export type HeadlineFragmentTone = "up" | "down" | "neutral";

/** A typed fragment of the narrative — components decide colors/arrows. */
export type HeadlineFragment =
  | { type: "text"; text: string }
  | { type: "amount"; value: number; tone: HeadlineFragmentTone }
  | { type: "mover"; descriptor: HeadlineMover; tone: HeadlineFragmentTone };

export interface HeadlineMover {
  id: string;
  name: string;
  descriptor: ChangeDescriptor;
}

export interface HeadlineModel {
  /** Used by the meta line above the headline. */
  metaLabel: string;
  /** Narrative paragraph, broken into fragments for styled rendering. */
  fragments: HeadlineFragment[];
  /** Compact comparison line — replaces the 4-stat strip. */
  summary: HeadlineSummary | null;
}

export interface HeadlineSummary {
  current: number;
  prior: number | null;
  delta: number | null;
  pct: number | null;
  showPct: boolean;
}

export interface BuildHeadlineInput {
  periodState: PeriodState;
  movers: (ChangeDescriptor & { id: string; name: string })[];
  currentTotal: number;
  priorTotal: number;
  priorLabel: string;
  metaLabel: string;
  t: HeadlineTranslator;
}

export function buildHeadline(input: BuildHeadlineInput): HeadlineModel {
  const { periodState, movers, currentTotal, priorTotal, priorLabel, metaLabel, t } = input;
  const normalizedPriorLabel = priorLabel.replace(/[.\s]+$/u, "");

  if (periodState.kind === "no_activity_either_side") {
    return {
      metaLabel,
      fragments: [{ type: "text", text: t("spending:whatChanged.headlineNoActivity") }],
      summary: null,
    };
  }

  if (periodState.kind === "no_prior_period") {
    return {
      // Suppress the meta label when there's nothing to compare against.
      metaLabel: "",
      fragments: [
        { type: "text", text: t("spending:whatChanged.headlineLeadPrefix") },
        { type: "amount", value: currentTotal, tone: "neutral" },
        {
          type: "text",
          text: t("spending:whatChanged.headlineNoPriorSuffix"),
        },
      ],
      // No summary line in this state — the narrative already carries the total.
      summary: null,
    };
  }

  // valid_comparison from here on.
  const netDelta = currentTotal - priorTotal;
  const direction: HeadlineFragmentTone = netDelta >= 0 ? "up" : "down";

  // Total Δ% has its own noise guard (we use the same base threshold as
  // per-category, applied to total spend).
  const summaryShowPct = priorTotal > 0 && Math.abs(netDelta) >= priorTotal * 0.005;
  const summary: HeadlineSummary = {
    current: currentTotal,
    prior: priorTotal,
    delta: netDelta,
    pct: priorTotal > 0 ? (netDelta / priorTotal) * 100 : null,
    showPct: summaryShowPct,
  };

  // Lead sentence: "You spent CA$X more/less than {priorLabel}."
  const lead: HeadlineFragment[] = [
    { type: "text", text: t("spending:whatChanged.headlineLeadPrefix") },
    {
      type: "amount",
      value: Math.abs(netDelta),
      tone: netDelta === 0 ? "neutral" : direction,
    },
    {
      type: "text",
      text: t(
        netDelta >= 0
          ? "spending:whatChanged.headlineMoreSuffix"
          : "spending:whatChanged.headlineLessSuffix",
        { priorLabel: normalizedPriorLabel },
      ),
    },
  ];

  if (netDelta === 0 || movers.length === 0) {
    return { metaLabel, fragments: lead, summary };
  }

  // Driver sentence.
  // Filter out no-activity rows; rank already applied upstream.
  const significantMovers = movers.filter((m) => m.kind !== "no_activity" && m.absDelta > 0);

  if (significantMovers.length === 0) {
    return { metaLabel, fragments: lead, summary };
  }

  // A rise is driven by something that rose, a drop by something that fell.
  const top = significantMovers.find((m) => Math.sign(m.delta) === Math.sign(netDelta));
  // Concentration gate: if no row owns enough of the movement, don't claim a driver.
  if (!top || (top.shareOfMovement ?? 0) < MIN_DRIVER_CONCENTRATION) {
    return {
      metaLabel,
      fragments: [
        ...lead,
        { type: "text", text: " " },
        {
          type: "text",
          text: t("spending:whatChanged.headlineSeveralDrivers"),
        },
      ],
      summary,
    };
  }

  const topTone: HeadlineFragmentTone = top.delta >= 0 ? "up" : "down";
  const topMover: HeadlineMover = { id: top.id, name: top.name, descriptor: top };

  const driverFragments: HeadlineFragment[] = [
    {
      type: "text",
      text: t(
        netDelta >= 0
          ? "spending:whatChanged.headlineRiseDriverPrefix"
          : "spending:whatChanged.headlineDropDriverPrefix",
      ),
    },
    { type: "mover", descriptor: topMover, tone: topTone },
    { type: "text", text: t("spending:whatChanged.headlineSentenceEnd") },
  ];

  // Optional second mover, only when it moves opposite the net direction and is material.
  const second = significantMovers.find(
    (m) =>
      Math.sign(m.delta) !== Math.sign(netDelta) &&
      (m.shareOfMovement ?? 0) >= MIN_DRIVER_CONCENTRATION,
  );
  if (second) {
    const secondTone: HeadlineFragmentTone = second.delta >= 0 ? "up" : "down";
    driverFragments.push(
      { type: "text", text: " " },
      {
        type: "mover",
        descriptor: { id: second.id, name: second.name, descriptor: second },
        tone: secondTone,
      },
      { type: "text", text: t("spending:whatChanged.headlineOppositeSuffix") },
    );
  }

  return {
    metaLabel,
    fragments: [...lead, ...driverFragments],
    summary,
  };
}
