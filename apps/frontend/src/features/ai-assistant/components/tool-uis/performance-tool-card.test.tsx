import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PerformanceToolUIContentImpl } from "./performance-tool-ui";

const privacy = vi.hoisted(() => ({ isBalanceHidden: false }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => privacy,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-return-method", () => ({
  useReturnMethod: () => ({ returnView: "moneyWeighted", setReturnView: vi.fn() }),
}));

type Props = ComponentProps<typeof PerformanceToolUIContentImpl>;

beforeEach(() => {
  privacy.isBalanceHidden = false;
});

it("opens the full figure of a shortened return, the other method's yearly one included", async () => {
  const user = userEvent.setup();
  const props = {
    args: {},
    result: {
      scope: { id: "a", currency: "USD" },
      period: { startDate: "2025-01-01", endDate: "2026-12-01" },
      returns: {
        twr: { period: 0.5, annualized: 2196, series: [] },
        moneyWeighted: { period: 0.4, annualized: 0.2, series: [] },
        returnOnCost: {},
      },
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
    },
    status: { type: "complete" },
  } as unknown as Props;
  render(<PerformanceToolUIContentImpl {...props} />);

  const yearly = screen.getByRole("button", { name: "+219,600.00%" });
  expect(yearly.parentElement).toHaveTextContent(/^\+219\.6K%\+219,600\.00% ann\.$/);
  await user.click(yearly);
  expect(await screen.findByRole("dialog")).toHaveTextContent("+219,600.00%");
});

/** A period whose return the engine could not compute, with a known amount. */
function withoutReturn(amount: number): Props {
  return {
    args: {},
    result: {
      scope: { id: "a", currency: "USD" },
      period: { startDate: "2026-01-01", endDate: "2026-11-13" },
      summary: { amount, amountStatus: "complete", percentStatus: "unavailable" },
      returns: { twr: {}, moneyWeighted: {}, returnOnCost: {} },
      dataQuality: { status: "partial", warnings: [], notApplicableReasons: [] },
    },
    status: { type: "complete" },
  } as unknown as Props;
}

describe("the period amount", () => {
  it("shows a gain in the gain colour when the return is unavailable", () => {
    render(<PerformanceToolUIContentImpl {...withoutReturn(54654)} />);

    expect(screen.getByText(/54,654/)).toHaveClass("text-gain");
  });

  it("shows a loss in the loss colour when the return is unavailable", () => {
    render(<PerformanceToolUIContentImpl {...withoutReturn(-1200)} />);

    expect(screen.getByText(/1,200/)).toHaveClass("text-loss");
  });

  it("stays muted while balances are hidden", () => {
    privacy.isBalanceHidden = true;
    render(<PerformanceToolUIContentImpl {...withoutReturn(54654)} />);

    expect(screen.getAllByText("\u2022\u2022\u2022\u2022\u2022")[0]).toHaveClass(
      "text-muted-foreground",
    );
  });
});
