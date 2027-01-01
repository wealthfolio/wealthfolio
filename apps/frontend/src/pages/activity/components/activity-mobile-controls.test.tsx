import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { ActivityMobileControls } from "./activity-mobile-controls";

vi.mock("./activity-mobile-filter-sheet", () => ({ ActivityMobileFilterSheet: () => null }));

async function openViewMenu(isCompactView: boolean) {
  const user = userEvent.setup();
  const onChange = vi.fn();
  const onCompactViewChange = vi.fn();
  render(
    <ActivityMobileControls
      accounts={[]}
      portfolios={[]}
      searchQuery=""
      onSearchQueryChange={vi.fn()}
      accountScope={{ type: "all" }}
      selectedActivityTypes={[]}
      statusFilter="all"
      selectedInstrumentTypes={[]}
      symbolOptions={[]}
      selectedAssetIds={[]}
      dateRange={undefined}
      onResetFilters={vi.fn()}
      isCompactView={isCompactView}
      onCompactViewChange={onCompactViewChange}
      displayOptions={[{ id: "price", label: "Price", checked: false, onChange }]}
      selection={{ active: false, disabled: false, onToggle: vi.fn() }}
      onFilterChange={vi.fn()}
    />,
  );
  await user.click(screen.getByRole("button", { name: "Display Options" }));
  return { user, onChange, onCompactViewChange };
}

describe("the phone list's view menu", () => {
  it("switches what compact rows show, and the view", async () => {
    const { user, onChange, onCompactViewChange } = await openViewMenu(true);

    await user.click(await screen.findByRole("switch", { name: "Price" }));
    expect(onChange).toHaveBeenCalledExactlyOnceWith(true);

    await user.click(screen.getByRole("button", { name: "Detailed view" }));
    expect(onCompactViewChange).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("offers no switches for detailed cards, which show every field", async () => {
    await openViewMenu(false);

    expect(await screen.findByRole("button", { name: "Compact view" })).toBeInTheDocument();
    expect(screen.queryByRole("switch")).toBeNull();
  });
});
