import { render, screen } from "@/test/render";
import { expect, it, vi } from "vitest";

import { WhenWhereStage } from "./when-where-stage";

vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("../../event-dialog-provider", () => ({
  useEventDialog: () => ({ openEventDialog: vi.fn() }),
}));
vi.mock("./when-you-spend-card", () => ({
  WhenYouSpendCard: () => <section aria-label="When you spend" />,
}));

it("puts where the money went between when and the events", () => {
  render(
    <WhenWhereStage
      heatmapActivities={[]}
      events={[]}
      taxonomyCategories={[]}
      currency="USD"
      rangeStart={new Date("2026-11-01T00:00:00Z")}
      rangeEnd={new Date("2026-11-30T23:59:59Z")}
      windowOffset={0}
      onPrevWindow={vi.fn()}
      onNextWindow={vi.fn()}
      payees={<section aria-label="Top payees" />}
    />,
  );
  const heatmap = screen.getByRole("region", { name: "When you spend" });
  const payees = screen.getByRole("region", { name: "Top payees" });
  const events = screen.getByRole("button", { name: "Create event" });
  expect(heatmap.compareDocumentPosition(payees)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(payees.compareDocumentPosition(events)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
});
