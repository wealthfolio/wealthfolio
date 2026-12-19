import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CashActivity } from "../types/cash-activity";
import { EventFormDialog } from "./event-form-dialog";

const mocks = vi.hoisted(() => ({ candidates: [] as unknown[] }));

vi.mock("../hooks/use-cash-activities", () => ({
  useCashActivities: () => ({ data: mocks.candidates, isFetching: false }),
  useSetActivityEvent: () => ({ mutateAsync: vi.fn() }),
}));
vi.mock("../hooks/use-spending-events", () => ({
  useEventTypes: () => ({ data: [], isError: false }),
  useEventTypeMutations: () => ({ create: { mutateAsync: vi.fn() } }),
  useSpendingEventMutations: () => ({
    create: { mutateAsync: vi.fn() },
    update: { mutateAsync: vi.fn() },
  }),
}));

function candidate(id: string, overrides: Partial<CashActivity>) {
  return {
    id,
    activityType: "WITHDRAWAL",
    activityDate: "2026-11-03T12:00:00Z",
    amount: "80",
    currency: "USD",
    cashFlowBucket: "spending",
    ...overrides,
  };
}

describe("EventFormDialog suggested transactions", () => {
  it("names each by its payee, its description, its note or its type", () => {
    const payee = { id: "p-cafe", name: "Corner Cafe" };
    mocks.candidates = [
      candidate("payee", { payee }),
      candidate("both", {
        payee: { id: "p-shop", name: "Corner Shop" },
        description: "CARD SHOP 12",
      }),
      candidate("description", { description: "CARD TESCO 3021", notes: "Weekly shop" }),
      candidate("note", { notes: "Landlord" }),
      candidate("type", {}),
      // A transfer between the user's own accounts has no payee.
      candidate("transfer", {
        activityType: "TRANSFER_OUT",
        cashFlowBucket: "neutral",
        transferLinkStatus: "linked",
        payee,
      }),
    ];
    render(
      <QueryClientProvider client={new QueryClient()}>
        <EventFormDialog open onOpenChange={vi.fn()} />
      </QueryClientProvider>,
    );

    const names = screen
      .getAllByRole("checkbox")
      .map((box) => box.closest("label")?.querySelector("span")?.textContent);
    expect(names).toEqual([
      "Corner Cafe",
      "Corner Shop",
      "CARD TESCO 3021",
      "Landlord",
      "WITHDRAWAL",
      "TRANSFER_OUT",
    ]);
  });
});
