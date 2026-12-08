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
    expect(dialog).toHaveTextContent(
      "Bank Sync wants to open auth.provider.example in your browser.",
    );
    expect(dialog).not.toHaveTextContent("comes back to this add-on");
    // Each value sits in its own <bdi>, so the name cannot reorder the host in RTL.
    expect([...dialog.querySelectorAll("bdi")].map((element) => element.textContent)).toEqual([
      "Bank Sync",
      "auth.provider.example",
    ]);

    await userEvent.click(screen.getByRole("button", { name: "Open" }));

    await expect(confirmed).resolves.toBe(true);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("says that the result comes back to the addon for a sign-in", async () => {
    render(<AddonExternalUrlConfirmDialog />);

    act(() => {
      void requestAddonExternalUrlConfirmation({ ...REQUEST, returnsResult: true });
    });

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent(
      "Bank Sync wants to open auth.provider.example in your browser. When you finish signing in, the result comes back to this add-on only.",
    );
  });

  it("renders markup in the addon name as text", async () => {
    render(<AddonExternalUrlConfirmDialog />);

    act(() => {
      void requestAddonExternalUrlConfirmation({
        ...REQUEST,
        addonName: "<destination>trusted.example</destination>",
      });
    });

    const dialog = await screen.findByRole("alertdialog");
    expect([...dialog.querySelectorAll("bdi")].map((element) => element.textContent)).toEqual([
      "<destination>trusted.example</destination>",
      "auth.provider.example",
    ]);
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
