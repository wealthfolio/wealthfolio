import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { entityImageRegistry } from "@/lib/entity-image-registry";
import type { EntityImageSummary } from "@/lib/types";
import { AccountTypeIconTile } from "./account-type-icon";

vi.mock("@/adapters", () => ({ getEntityImage: vi.fn().mockResolvedValue(null) }));

function logo(entityType: "account" | "platform", entityId: string): EntityImageSummary {
  return {
    entityType,
    entityId,
    role: "logo",
    displayCode: null,
    sha256: `sha-${entityType}-${entityId}`,
    updatedAt: "2026-11-29T00:00:00Z",
  };
}

function prime(entityType: "account" | "platform", entityId: string) {
  entityImageRegistry.prime(`sha-${entityType}-${entityId}`, `data:image/png;base64,${entityId}`);
}

const imageSrc = (container: HTMLElement) => container.querySelector("img")?.getAttribute("src");

describe("AccountTypeIconTile", () => {
  afterEach(() => entityImageRegistry.reset());

  it("shows the account's uploaded logo first", () => {
    entityImageRegistry.setIndex([logo("account", "acc"), logo("platform", "IBKR")]);
    prime("account", "acc");
    prime("platform", "IBKR");
    const { container } = render(
      <AccountTypeIconTile accountType="SECURITIES" accountId="acc" platformId="IBKR" />,
    );
    expect(imageSrc(container)).toBe("data:image/png;base64,acc");
    expect(container.querySelector('[data-slot="icon-tile"]')?.className).not.toContain("bg-white");
  });

  it("falls back to its platform's uploaded logo", () => {
    entityImageRegistry.setIndex([logo("platform", "IBKR")]);
    prime("platform", "IBKR");
    const { container } = render(
      <AccountTypeIconTile accountType="SECURITIES" accountId="acc" platformId="IBKR" />,
    );
    expect(imageSrc(container)).toBe("data:image/png;base64,IBKR");
  });

  it("falls back to the account type icon, and requests nothing, without a broker logo", () => {
    const { container } = render(
      <AccountTypeIconTile accountType="SECURITIES" accountId="acc" platformId="IBKR" />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });

  describe("given a broker logo", () => {
    const brokerLogo = "https://logos.test/ibkr.png";
    const requested: string[] = [];
    let loads = true;

    // jsdom loads no images, and the avatar shows one only once it loaded.
    beforeEach(() => {
      requested.length = 0;
      loads = true;
      vi.stubGlobal(
        "Image",
        class {
          onload?: () => void;
          onerror?: () => void;
          set src(value: string) {
            requested.push(value);
            queueMicrotask(() => (loads ? this.onload?.() : this.onerror?.()));
          }
        },
      );
    });
    afterEach(() => vi.unstubAllGlobals());

    const view = () =>
      render(
        <AccountTypeIconTile
          accountType="SECURITIES"
          accountId="acc"
          platformId="IBKR"
          brokerLogo={brokerLogo}
        />,
      ).container;

    it("shows it when nothing was uploaded", async () => {
      const container = view();
      await waitFor(() => expect(imageSrc(container)).toBe(brokerLogo));
    });

    it("does not request it when a logo was uploaded", () => {
      entityImageRegistry.setIndex([logo("platform", "IBKR")]);
      prime("platform", "IBKR");
      expect(imageSrc(view())).toBe("data:image/png;base64,IBKR");
      expect(requested).toEqual([]);
    });

    it("shows the account type icon, and does not request it, while an uploaded logo loads", async () => {
      entityImageRegistry.setIndex([logo("platform", "IBKR")]);
      const container = view();
      expect(container.querySelector("svg")).not.toBeNull();
      act(() => prime("platform", "IBKR"));
      await waitFor(() => expect(imageSrc(container)).toBe("data:image/png;base64,IBKR"));
      expect(requested).toEqual([]);
    });

    it("keeps the account type icon when it can't load", async () => {
      loads = false;
      const container = view();
      await waitFor(() => expect(requested).toEqual([brokerLogo]));
      expect(container.querySelector("img")).toBeNull();
      expect(container.querySelector("svg")).not.toBeNull();
    });
  });
});
