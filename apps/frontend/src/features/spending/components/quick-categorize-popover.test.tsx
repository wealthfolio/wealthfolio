import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { Sheet, SheetContent, SheetNavigation, SheetTitle } from "@wealthfolio/ui";
import { expect, it, vi } from "vitest";

import {
  QuickCategorizePopover,
  type QuickCategorizePopoverProps,
} from "./quick-categorize-popover";

const viewport = vi.hoisted(() => ({ mobile: false }));
vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  useIsMobileViewport: () => viewport.mobile,
}));

vi.mock("@/hooks/use-taxonomies", () => {
  const categories = {
    // Children's sortOrder restarts per parent, so a flat sort would put
    // "Restaurants" (0) and "Coffee" (1) ahead of "Groceries" (1).
    spending_categories: [
      { id: "food", name: "Food & Dining", parentId: null, sortOrder: 2 },
      { id: "coffee", name: "Coffee", parentId: "food", sortOrder: 1 },
      { id: "restaurants", name: "Restaurants", parentId: "food", sortOrder: 0 },
      { id: "groceries", name: "Groceries", parentId: null, sortOrder: 1 },
      { id: "orphan", name: "Orphan", parentId: "deleted", sortOrder: 0 },
    ],
    income_sources: [],
    savings_categories: [{ id: "reserve", name: "Emergency Fund", parentId: null, sortOrder: 1 }],
  };
  return {
    useTaxonomy: (id: keyof typeof categories) => ({ data: { categories: categories[id] } }),
  };
});

if (typeof ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
}
if (!HTMLElement.prototype.scrollIntoView) {
  HTMLElement.prototype.scrollIntoView = () => undefined;
}

function renderPicker(props: Partial<QuickCategorizePopoverProps> = {}) {
  render(
    <QuickCategorizePopover
      scope="expense"
      selectedCategoryId={null}
      onSelect={vi.fn()}
      trigger={<button type="button">Pick</button>}
      {...props}
    />,
  );
}

it("offers savings explicitly without changing the spending category on cancel", async () => {
  const user = userEvent.setup();
  const onSavingChange = vi.fn();
  const onSelect = vi.fn();
  renderPicker({ selectedCategoryId: "coffee", onSavingChange, onSelect });
  await user.click(screen.getByRole("button", { name: "Pick" }));
  await user.click(screen.getByText("Count as savings"));
  expect(screen.queryByText("Coffee")).not.toBeInTheDocument();
  await user.click(screen.getByText("Use automatic classification"));
  expect(onSavingChange).not.toHaveBeenCalled();
  await user.click(screen.getByText("Count as savings"));
  await user.click(screen.getByText("Emergency Fund"));
  expect(onSavingChange).toHaveBeenCalledExactlyOnceWith("reserve");
  expect(onSelect).not.toHaveBeenCalled();
});

it("lists each parent followed by its children in sibling order", async () => {
  const user = userEvent.setup();
  renderPicker();

  await user.click(screen.getByRole("button", { name: "Pick" }));

  expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual([
    "Orphan",
    "Groceries",
    "Food & Dining",
    "Restaurants",
    "Coffee",
  ]);
});

it("keeps the parent above a matching child and highlights the match", async () => {
  const user = userEvent.setup();
  renderPicker();

  await user.click(screen.getByRole("button", { name: "Pick" }));
  await user.type(screen.getByRole("combobox"), "co");

  expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual([
    "Food & Dining",
    "Coffee",
  ]);
  expect(screen.getByRole("option", { name: "Food & Dining" })).toHaveAttribute(
    "aria-disabled",
    "true",
  );
  expect(screen.getByRole("option", { name: "Coffee" })).toHaveAttribute("aria-selected", "true");
});

it("keeps the category when a search matches nothing and Enter is pressed", async () => {
  const user = userEvent.setup();
  const onClear = vi.fn();
  renderPicker({ selectedCategoryId: "coffee", onClear });

  await user.click(screen.getByRole("button", { name: "Pick" }));
  expect(screen.getByRole("option", { name: "Clear category" })).toBeInTheDocument();

  await user.type(screen.getByRole("combobox"), "grocceries{Enter}");

  expect(onClear).not.toHaveBeenCalled();
  expect(screen.queryByRole("option")).not.toBeInTheDocument();
  expect(screen.getByText("No categories found.")).toBeInTheDocument();
});

it("opens as a titled bottom sheet on phones and still selects a category", async () => {
  viewport.mobile = true;
  try {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    renderPicker({ onSelect });

    await user.click(screen.getByRole("button", { name: "Pick" }));

    expect(screen.getByRole("dialog", { name: "Pick a category" })).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: "Coffee" }));
    expect(onSelect).toHaveBeenCalledWith("spending_categories", "coffee");
  } finally {
    viewport.mobile = false;
  }
});

it("opens as a screen of a phone form's sheet, not as a second sheet", async () => {
  const user = userEvent.setup();
  const onSelect = vi.fn();
  render(
    <Sheet open>
      <SheetContent side="bottom">
        <SheetNavigation>
          <SheetTitle>Add expense</SheetTitle>
          <QuickCategorizePopover
            scope="expense"
            selectedCategoryId={null}
            onSelect={onSelect}
            trigger={<button type="button">Pick</button>}
          />
        </SheetNavigation>
      </SheetContent>
    </Sheet>,
  );

  await user.click(screen.getByRole("button", { name: "Pick" }));

  expect(screen.getByRole("dialog", { name: "Pick a category" })).toBeInTheDocument();
  expect(document.querySelectorAll('[data-slot="sheet-content"]')).toHaveLength(1);
  await user.click(screen.getByRole("option", { name: "Coffee" }));
  expect(onSelect).toHaveBeenCalledWith("spending_categories", "coffee");
  expect(screen.queryByRole("dialog", { name: "Pick a category" })).not.toBeInTheDocument();
});
