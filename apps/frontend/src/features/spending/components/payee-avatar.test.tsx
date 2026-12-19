import { render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { getEntityImage } from "@/adapters";
import { entityImageRegistry } from "@/lib/entity-image-registry";
import { PayeeAvatar } from "./payee-avatar";

vi.mock("@/adapters", () => ({ getEntityImage: vi.fn() }));

/** The avatar shows an image once a probe of it loads, which jsdom never does. */
class LoadedImage extends EventTarget {
  complete = true;
  naturalWidth = 1;
  onload: (() => void) | null = null;
  set src(_: string) {
    queueMicrotask(() => {
      this.onload?.();
      this.dispatchEvent(new Event("load"));
    });
  }
}

const UPLOADED = "data:image/png;base64,UPLOADED";
const BRAND = "/ticker-logos/NFLX.png";
const netflix = { id: "p-1", name: "Net Flix", brandLogo: "NFLX", icon: null, color: null };

const index = (entityId: string) =>
  entityImageRegistry.setIndex([
    {
      entityType: "payee",
      entityId,
      role: "logo",
      displayCode: null,
      sha256: "sha",
      updatedAt: "2026-12-01T00:00:00Z",
    },
  ]);
const shown = (container: HTMLElement) => container.querySelector("img")?.getAttribute("src");

beforeEach(() => {
  vi.stubGlobal("Image", LoadedImage);
  // Never answers unless a test says otherwise.
  vi.mocked(getEntityImage).mockReset();
  vi.mocked(getEntityImage).mockReturnValue(new Promise(() => undefined));
});
afterEach(() => {
  vi.unstubAllGlobals();
  entityImageRegistry.reset();
});

it("shows the uploaded logo, then the brand's, then the icon, then the initials", async () => {
  index("p-1");
  entityImageRegistry.prime("sha", UPLOADED);
  const { container, rerender } = render(<PayeeAvatar payee={netflix} />);
  await waitFor(() => expect(shown(container)).toBe(UPLOADED));

  // The other payee has no logo of its own.
  rerender(<PayeeAvatar payee={{ ...netflix, id: "p-2" }} />);
  await waitFor(() => expect(shown(container)).toBe(BRAND));

  rerender(<PayeeAvatar payee={{ ...netflix, id: "p-2", brandLogo: null, icon: "Coffee" }} />);
  await waitFor(() => expect(container.querySelector("svg")).not.toBeNull());
  expect(shown(container)).toBeUndefined();

  rerender(<PayeeAvatar payee={{ ...netflix, id: "p-2", brandLogo: null }} />);
  expect(container).toHaveTextContent("NF");
});

it("loads the uploaded logo without showing the brand's meanwhile", async () => {
  let load: (image: Awaited<ReturnType<typeof getEntityImage>>) => void = () => undefined;
  vi.mocked(getEntityImage).mockReturnValue(new Promise((resolve) => (load = resolve)));
  index("p-1");
  const { container } = render(<PayeeAvatar payee={netflix} />);
  await waitFor(() => expect(getEntityImage).toHaveBeenCalledWith("payee", "p-1", "logo"));
  expect(shown(container)).toBeUndefined();
  expect(container).toHaveTextContent("NF");

  load({
    id: "payee:p-1:logo",
    entityType: "payee",
    entityId: "p-1",
    role: "logo",
    mimeType: "image/png",
    dataBase64: "UPLOADED",
    sha256: "sha",
    width: 1,
    height: 1,
    createdAt: "2026-12-01T00:00:00Z",
    updatedAt: "2026-12-01T00:00:00Z",
  });
  await waitFor(() => expect(shown(container)).toBe(UPLOADED));
});

it("shows a chosen logo first, and looks none up for a brand", async () => {
  index("p-1");
  const chosen = "data:image/png;base64,CHOSEN";
  const { container, rerender } = render(<PayeeAvatar payee={netflix} src={chosen} />);
  await waitFor(() => expect(shown(container)).toBe(chosen));

  vi.mocked(getEntityImage).mockClear();
  rerender(<PayeeAvatar payee={{ name: "Netflix", brandLogo: "NFLX" }} />);
  await waitFor(() => expect(shown(container)).toBe(BRAND));
  expect(getEntityImage).not.toHaveBeenCalled();
});
