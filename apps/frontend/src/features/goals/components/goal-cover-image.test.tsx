import { fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { entityImageRegistry } from "@/lib/entity-image-registry";
import { GoalCoverImage } from "./goal-card";

vi.mock("@/adapters", () => ({ getEntityImage: vi.fn().mockResolvedValue(null) }));

const goal = { id: "g1", goalType: "home", coverImageKey: "car" } as const;
const src = (container: HTMLElement) => container.querySelector("img")?.getAttribute("src");

describe("GoalCoverImage", () => {
  afterEach(() => entityImageRegistry.reset());

  it("shows the uploaded cover first", () => {
    entityImageRegistry.setIndex([
      {
        entityType: "goal",
        entityId: "g1",
        role: "cover",
        displayCode: null,
        sha256: "sha-cover",
        updatedAt: "2026-11-29T00:00:00Z",
      },
    ]);
    entityImageRegistry.prime("sha-cover", "data:image/jpeg;base64,cover");
    const { container } = render(<GoalCoverImage goal={goal} />);
    expect(src(container)).toBe("data:image/jpeg;base64,cover");
  });

  it("falls back to the bundled cover key, then the type default, then nothing", () => {
    const { container } = render(<GoalCoverImage goal={goal} />);
    expect(src(container)).toBe("/goals/car.png");

    fireEvent.error(container.querySelector("img")!);
    expect(src(container)).toBe("/goals/home.png");

    fireEvent.error(container.querySelector("img")!);
    expect(container.querySelector("img")).toBeNull();
  });
});
