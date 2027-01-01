import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { AddonStoreBrowser } from "./addon-store-browser";

const openUrlInBrowser = vi.hoisted(() => vi.fn());

vi.mock("@/adapters", () => ({ openUrlInBrowser }));
vi.mock("@/hooks/use-name-comparator", () => ({
  useNameComparator: () => (a: string, b: string) => a.localeCompare(b),
}));
vi.mock("./addon-permission-dialog", () => ({ PermissionDialog: () => null }));
vi.mock("./addon-store-card", () => ({
  AddonStoreCard: ({ listing }: { listing: { name: string } }) => <div>{listing.name}</div>,
}));
vi.mock("../hooks/use-addon-actions", () => ({
  useAddonActions: () => ({ permissionDialog: { open: false }, setPermissionDialog: vi.fn() }),
}));
vi.mock("../hooks/use-addon-store", () => ({
  useAddonStore: () => ({
    storeListings: [
      { id: "official", name: "Official Add-on", description: "", author: "", tags: [] },
    ],
    isLoadingStore: false,
    isAddonInstalling: () => false,
    isRatingSubmitting: () => false,
  }),
}));

it("links to the community add-ons, also when a search finds nothing", () => {
  render(<AddonStoreBrowser installedAddonIds={[]} />);
  expect(screen.getByText("Official Add-on")).toBeInTheDocument();

  fireEvent.change(screen.getByRole("textbox"), { target: { value: "revolut" } });
  expect(screen.queryByText("Official Add-on")).toBeNull();

  const link = screen.getByRole("link", { name: "Browse add-ons" });
  expect(link).toHaveAttribute("href", "https://wealthfolio.app/addons/community/");
  fireEvent.click(link);
  expect(openUrlInBrowser).toHaveBeenCalledWith("https://wealthfolio.app/addons/community/");
});
