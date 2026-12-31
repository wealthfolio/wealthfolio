import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { AddonCardMenu } from "./addon-card-menu";

function renderMenu(props: Partial<React.ComponentProps<typeof AddonCardMenu>> = {}) {
  const handlers = { onViewPermissions: vi.fn(), onRate: vi.fn(), onRemove: vi.fn() };
  render(
    <AddonCardMenu
      addonName="Some Add-on"
      isRemoving={false}
      isPinned={false}
      {...handlers}
      {...props}
    />,
  );
  return handlers;
}

const trigger = () => screen.getByRole("button", { name: "Actions for Some Add-on" });

it("removes the add-on only after a confirmation", async () => {
  const { onRemove } = renderMenu();

  fireEvent.click(trigger());
  fireEvent.click(await screen.findByRole("menuitem", { name: "Remove add-on" }));
  expect(await screen.findByRole("alertdialog")).toHaveTextContent(
    "Are you sure you want to remove Some Add-on?",
  );
  expect(onRemove).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  expect(onRemove).toHaveBeenCalledOnce();
});

it("offers pinning only for an add-on with a page", async () => {
  renderMenu();
  fireEvent.click(trigger());
  expect(await screen.findByRole("menuitem", { name: "Rate add-on" })).toBeInTheDocument();
  expect(screen.queryByRole("menuitem", { name: /pin/i })).toBeNull();
});

it("unpins a pinned add-on", async () => {
  const onTogglePin = vi.fn();
  renderMenu({ isPinned: true, onTogglePin });
  fireEvent.click(trigger());
  fireEvent.click(await screen.findByRole("menuitem", { name: "Unpin from navigation" }));
  expect(onTogglePin).toHaveBeenCalledOnce();
});

it("is unavailable while the add-on is being removed", () => {
  renderMenu({ isRemoving: true });
  expect(trigger()).toBeDisabled();
});
