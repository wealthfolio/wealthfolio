import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { expect, it, vi } from "vitest";

import type { EventSpendingSummary } from "../../../types/event";
import { EventDetailPanel } from "./event-detail-panel";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

vi.mock("../../event-dialog-provider", () => ({
  useEventDialog: () => ({ openEventDialog: vi.fn() }),
}));

vi.mock("../../../hooks/use-spending-events", () => ({
  useSpendingEvents: () => ({ data: [] }),
  useSpendingEventMutations: () => ({ update: { mutate: vi.fn() } }),
}));

const event: EventSpendingSummary = {
  eventId: "e-1",
  eventName: "Trip",
  eventTypeId: "t-1",
  eventTypeName: "Travel",
  eventTypeColor: null,
  startDate: "2026-11-02T00:00:00",
  endDate: "2026-11-06T00:00:00",
  totalSpending: 120,
  transactionCount: 3,
  currency: "USD",
  byCategory: {},
  dailySpending: {},
};

function Destination() {
  const location = useLocation();
  return <p data-testid="destination">{location.pathname + location.search}</p>;
}

it("keeps the payee filter when opening an event's transactions", async () => {
  render(
    <MemoryRouter initialEntries={["/insights"]}>
      <Routes>
        <Route
          path="/insights"
          element={
            <EventDetailPanel
              event={event}
              events={[event]}
              taxonomyCategories={[]}
              currency="USD"
              heatmapActivities={[]}
              onSelect={vi.fn()}
              payeeIds={["p-1"]}
            />
          }
        />
        <Route path="/activities" element={<Destination />} />
      </Routes>
    </MemoryRouter>,
  );

  await userEvent.click(screen.getByRole("button", { name: "Tag transactions in this period" }));

  expect(screen.getByTestId("destination")).toHaveTextContent(
    "/activities?tab=spending&from=2026-11-02&to=2026-11-06&payees=p-1",
  );
});
