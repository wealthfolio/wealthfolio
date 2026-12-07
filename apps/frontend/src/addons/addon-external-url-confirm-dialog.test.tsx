import { act, render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import {
  getAddonExternalUrlConfirmation,
  requestAddonExternalUrlConfirmation,
  settleAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";
import { AddonExternalUrlConfirmDialog } from "./addon-external-url-confirm-dialog";

const REQUEST = { addonId: "bank-addon", addonName: "Bank Sync", host: "auth.provider.example" };

describe("AddonExternalUrlConfirmDialog", () => {
  afterEach(() => {
    act(() => settleAddonExternalUrlConfirmation(false));
  });

  it("stays closed while no addon asks to open a page", () => {
    render(<AddonExternalUrlConfirmDialog />);

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("shows the addon name and host, and confirms on Open", async () => {
    render(<AddonExternalUrlConfirmDialog />);

    let confirmed!: Promise<boolean>;
    act(() => {
      confirmed = requestAddonExternalUrlConfirmation(REQUEST);
    });

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Bank Sync");
    expect(dialog).toHaveTextContent("auth.provider.example");

    await userEvent.click(screen.getByRole("button", { name: "Open" }));

    await expect(confirmed).resolves.toBe(true);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("declines on Cancel", async () => {
    render(<AddonExternalUrlConfirmDialog />);

    let confirmed!: Promise<boolean>;
    act(() => {
      confirmed = requestAddonExternalUrlConfirmation(REQUEST);
    });

    await userEvent.click(await screen.findByRole("button", { name: "Cancel" }));

    await expect(confirmed).resolves.toBe(false);
  });

  it("declines a pending request when it unmounts, so it cannot come back later", async () => {
    const { unmount } = render(<AddonExternalUrlConfirmDialog />);

    let confirmed!: Promise<boolean>;
    act(() => {
      confirmed = requestAddonExternalUrlConfirmation(REQUEST);
    });
    await screen.findByRole("alertdialog");
    unmount();

    await expect(confirmed).resolves.toBe(false);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("refuses requests made while it is unmounted", async () => {
    const { unmount } = render(<AddonExternalUrlConfirmDialog />);
    unmount();

    await expect(requestAddonExternalUrlConfirmation(REQUEST)).rejects.toThrow(
      "cannot be confirmed right now",
    );

    render(<AddonExternalUrlConfirmDialog />);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });
});
