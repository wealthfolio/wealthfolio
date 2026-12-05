import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { CategoryRankedBar, GroupedCategoryBlock } from "./spending-tab-content";

const privacy = vi.hoisted(() => ({ hidden: false }));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: privacy.hidden }),
}));

beforeEach(() => {
  privacy.hidden = false;
});

const rows = [
  { id: "groceries", name: "Groceries", amount: 1234567.5, color: null, icon: null },
  { id: "travel", name: "Travel", amount: 765432.5, color: null, icon: null },
];

const hrefFor = (id: string) => `/activities?category=${id}`;

describe("CategoryRankedBar (flat layout)", () => {
  function renderBar() {
    return render(
      <MemoryRouter>
        <CategoryRankedBar
          rows={rows}
          total={2000000}
          currency="USD"
          themeColor="#336699"
          hasNoIncludedAccounts={false}
          activityHrefFor={hrefFor}
        />
      </MemoryRouter>,
    );
  }

  it("titles the name and the full amount", () => {
    renderBar();

    expect(screen.getByTitle("Groceries")).toBeInTheDocument();
    expect(screen.getByTitle("$1,234,567.50")).toHaveTextContent("$1,234,567.50");
  });

  it("reveals a clipped amount from the keyboard or by tapping the amount", async () => {
    const user = userEvent.setup();
    renderBar();

    const amount = screen.getByTitle("$1,234,567.50");
    Object.defineProperties(amount, {
      clientWidth: { value: 100 },
      scrollWidth: { value: 150 },
    });
    const row = screen.getByRole("link", { name: /Groceries/ });
    await user.tab();
    expect(row).toHaveFocus();
    expect(await screen.findByRole("tooltip")).toHaveTextContent("$1,234,567.50");

    await user.tab();
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    await user.click(amount);
    expect(await screen.findByRole("tooltip")).toHaveTextContent("$1,234,567.50");
  });

  it("drops the amount titles when balances are hidden but keeps the name", () => {
    privacy.hidden = true;
    renderBar();

    expect(screen.getByTitle("Groceries")).toBeInTheDocument();
    expect(screen.queryByTitle("$1,234,567.50")).not.toBeInTheDocument();
    expect(screen.queryByTitle(/\$/)).not.toBeInTheDocument();
    expect(screen.getAllByText("••••").length).toBeGreaterThan(0);
  });
});

describe("GroupedCategoryBlock", () => {
  const bucket = {
    id: "needs",
    name: "Needs",
    color: null,
    categories: rows,
    total: 2000000,
  };

  function renderBlock() {
    return render(
      <MemoryRouter>
        <GroupedCategoryBlock
          bucket={bucket}
          total={2000000}
          currency="USD"
          themeColor="#336699"
          activityHrefFor={hrefFor}
        />
      </MemoryRouter>,
    );
  }

  it("titles group and category names and amounts", async () => {
    renderBlock();
    await userEvent.setup().click(screen.getByRole("button"));

    expect(screen.getByTitle("Needs")).toBeInTheDocument();
    expect(screen.getByTitle("Travel")).toBeInTheDocument();
    expect(screen.getByTitle("$2,000,000.00")).toHaveTextContent("$2,000,000.00");
    expect(screen.getByTitle("$765,432.50")).toHaveTextContent("$765,432.50");
  });

  it("omits amount titles when balances are hidden", async () => {
    privacy.hidden = true;
    renderBlock();
    await userEvent.setup().click(screen.getByRole("button"));

    expect(screen.getByTitle("Needs")).toBeInTheDocument();
    expect(screen.queryByTitle(/\$/)).not.toBeInTheDocument();
    expect(screen.getAllByText("••••").length).toBeGreaterThan(0);
  });
});
