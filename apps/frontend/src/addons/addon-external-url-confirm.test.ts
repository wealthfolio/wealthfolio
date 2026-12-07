import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  cancelAddonExternalUrlConfirmation,
  getAddonExternalUrlConfirmation,
  mountAddonExternalUrlConfirmationDialog,
  requestAddonExternalUrlConfirmation,
  settleAddonExternalUrlConfirmation,
  subscribeAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";

const REQUEST = { addonId: "bank-addon", addonName: "Bank Sync", host: "auth.provider.example" };

describe("addon external URL confirmation", () => {
  let unmountDialog: () => void;

  beforeEach(() => {
    unmountDialog = mountAddonExternalUrlConfirmationDialog();
  });

  afterEach(() => {
    unmountDialog();
  });

  it("exposes the pending request and resolves with the user's answer", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeAddonExternalUrlConfirmation(listener);

    const confirmed = requestAddonExternalUrlConfirmation(REQUEST);
    expect(getAddonExternalUrlConfirmation()).toEqual(REQUEST);
    settleAddonExternalUrlConfirmation(true);

    await expect(confirmed).resolves.toBe(true);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(listener).toHaveBeenCalledTimes(2);
    unsubscribe();
  });

  it("resolves to false when the user cancels", async () => {
    const confirmed = requestAddonExternalUrlConfirmation(REQUEST);
    settleAddonExternalUrlConfirmation(false);

    await expect(confirmed).resolves.toBe(false);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("refuses a request while another one is waiting", async () => {
    const first = requestAddonExternalUrlConfirmation(REQUEST);

    await expect(
      requestAddonExternalUrlConfirmation({
        addonId: "other-addon",
        addonName: "Other",
        host: "other.example",
      }),
    ).rejects.toThrow("already waiting for confirmation");
    expect(getAddonExternalUrlConfirmation()).toEqual(REQUEST);

    settleAddonExternalUrlConfirmation(true);
    await expect(first).resolves.toBe(true);
  });

  it("declines the pending request only for the addon that owns it", async () => {
    const confirmed = requestAddonExternalUrlConfirmation(REQUEST);

    cancelAddonExternalUrlConfirmation("other-addon");
    expect(getAddonExternalUrlConfirmation()).toEqual(REQUEST);

    cancelAddonExternalUrlConfirmation("bank-addon");
    await expect(confirmed).resolves.toBe(false);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("refuses requests while the dialog is unmounted", async () => {
    unmountDialog();

    await expect(requestAddonExternalUrlConfirmation(REQUEST)).rejects.toThrow(
      "cannot be confirmed right now",
    );
    expect(getAddonExternalUrlConfirmation()).toBeNull();

    unmountDialog = mountAddonExternalUrlConfirmationDialog();
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("declines the pending request when the dialog unmounts", async () => {
    const confirmed = requestAddonExternalUrlConfirmation(REQUEST);

    unmountDialog();

    await expect(confirmed).resolves.toBe(false);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("ignores answers when nothing is waiting", () => {
    expect(() => settleAddonExternalUrlConfirmation(true)).not.toThrow();
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });
});
