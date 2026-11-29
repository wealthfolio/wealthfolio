import { render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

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
  });

  it("falls back to its platform's uploaded logo", () => {
    entityImageRegistry.setIndex([logo("platform", "IBKR")]);
    prime("platform", "IBKR");
    const { container } = render(
      <AccountTypeIconTile accountType="SECURITIES" accountId="acc" platformId="IBKR" />,
    );
    expect(imageSrc(container)).toBe("data:image/png;base64,IBKR");
  });

  it("falls back to the account type icon, never a remote platform logo", () => {
    const { container } = render(
      <AccountTypeIconTile accountType="SECURITIES" accountId="acc" platformId="IBKR" />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });
});
