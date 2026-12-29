import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { expect, it, vi } from "vitest";
import { PerformanceToolUIContentImpl } from "./performance-tool-ui";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-return-method", () => ({
  useReturnMethod: () => ({ returnView: "moneyWeighted", setReturnView: vi.fn() }),
}));

type Props = ComponentProps<typeof PerformanceToolUIContentImpl>;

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
