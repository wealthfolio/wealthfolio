import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";
import { Activity, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { entityImageRegistry } from "@/lib/entity-image-registry";
import { LogoImageError, type NormalizedLogoImage } from "@/lib/normalize-entity-image";
import type { EntityImageSummary } from "@/lib/types";
import { AssetLogoDialog } from "./asset-logo-dialog";

const { normalizeEntityImage, setLogoMutate, resetLogoMutate, hooks } = vi.hoisted(() => ({
  normalizeEntityImage: vi.fn<(file: Blob, mode: string) => Promise<NormalizedLogoImage>>(),
  setLogoMutate: vi.fn<(vars: { entityId: string; dataBase64: string }) => Promise<void>>(),
  resetLogoMutate: vi.fn<(slot: { entityId: string }) => Promise<void>>(),
  hooks: { useSetLogo: (() => undefined) as () => unknown },
}));

// The Dialog renders through a portal; swap it for plain markup so queries work.
vi.mock("@wealthfolio/ui", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@wealthfolio/ui")>()),
  Dialog: ({
    open,
    onOpenChange,
    children,
  }: {
    open: boolean;
    onOpenChange: (open: boolean, details: { cancel: () => void }) => void;
    children: ReactNode;
  }) =>
    open ? (
      <div>
        {children}
        {/* Escape, the close button and an outside click all ask to close. */}
        <button type="button" onClick={() => onOpenChange(false, { cancel: () => undefined })}>
          Dismiss
        </button>
      </div>
    ) : null,
  DialogContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  DialogHeader: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  DialogFooter: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  DialogTitle: ({ children }: { children: ReactNode }) => <h2>{children}</h2>,
  DialogDescription: ({ children }: { children: ReactNode }) => <p>{children}</p>,
}));

vi.mock("@/lib/normalize-entity-image", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/normalize-entity-image")>()),
  normalizeEntityImage,
}));

vi.mock("@/hooks/use-entity-images", () => ({
  useEntityImageMutations: () => ({
    setImage: hooks.useSetLogo(),
    resetImage: { mutateAsync: resetLogoMutate, isPending: false },
  }),
}));

vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("@/adapters", () => ({ getEntityImage: vi.fn().mockResolvedValue(null) }));

function normalized(tag: string): NormalizedLogoImage {
  return {
    mimeType: "image/png",
    blob: new Blob(["x"], { type: "image/png" }),
    width: 256,
    height: 256,
    dataBase64: tag,
    dataUri: `data:image/png;base64,${tag}`,
  };
}

function selectFile(name = "logo.png") {
  const input = screen.getByTestId("entity-image-file-input");
  const file = new File(["png"], name, { type: "image/png" });
  fireEvent.change(input, { target: { files: [file] } });
  return file;
}

function renderDialog(onOpenChange = vi.fn()) {
  render(
    <AssetLogoDialog
      open
      onOpenChange={onOpenChange}
      assetId="asset-1"
      symbol="AAPL"
      name="Apple Inc."
    />,
  );
  return onOpenChange;
}

describe("AssetLogoDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    entityImageRegistry.reset();
    hooks.useSetLogo = () => ({ mutateAsync: setLogoMutate, isPending: false });
  });

  it("shows the Default badge, no Reset, and a disabled Save until an image is ready", () => {
    renderDialog();

    expect(screen.getByText("Default")).toBeInTheDocument();
    expect(screen.queryByTestId("entity-image-reset")).not.toBeInTheDocument();
    expect(screen.getByTestId("entity-image-save")).toBeDisabled();
    expect(screen.getByText("AAPL · Apple Inc.")).toBeInTheDocument();
    expect(screen.getByTestId("asset-logo-preview")).toHaveAttribute(
      "data-preview-source",
      "current",
    );
  });

  it("previews the normalized image and saves it, closing on success", async () => {
    normalizeEntityImage.mockResolvedValue(normalized("READY"));
    setLogoMutate.mockResolvedValue(undefined);
    const onOpenChange = renderDialog();

    const file = selectFile();
    expect(normalizeEntityImage).toHaveBeenCalledWith(file, "logo");

    await waitFor(() =>
      expect(screen.getByTestId("asset-logo-preview")).toHaveAttribute(
        "data-preview-source",
        "new",
      ),
    );
    const save = screen.getByTestId("entity-image-save");
    expect(save).toBeEnabled();

    fireEvent.click(save);

    expect(setLogoMutate).toHaveBeenCalledWith({
      entityType: "asset",
      entityId: "asset-1",
      role: "logo",
      dataBase64: "READY",
      displayCode: "AAPL",
    });
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
  });

  it("shows the normalization error inline and keeps Save disabled", async () => {
    normalizeEntityImage.mockRejectedValue(new LogoImageError("too_large_input"));
    renderDialog();

    selectFile();

    await waitFor(() => expect(screen.getByTestId("entity-image-error")).toBeInTheDocument());
    expect(screen.getByTestId("entity-image-error")).toHaveTextContent(
      "That file is too large. Choose an image under 10 MB.",
    );
    expect(screen.getByTestId("entity-image-save")).toBeDisabled();
  });

  it("keeps the preview and Save enabled when saving fails (the hook toasts)", async () => {
    normalizeEntityImage.mockResolvedValue(normalized("READY"));
    setLogoMutate.mockRejectedValue(new Error("image exceeds 150 KB"));
    const onOpenChange = renderDialog();

    selectFile();
    await waitFor(() => expect(screen.getByTestId("entity-image-save")).toBeEnabled());
    fireEvent.click(screen.getByTestId("entity-image-save"));
    // Let the refused save settle.
    await act(() => Promise.resolve());

    expect(screen.getByTestId("asset-logo-preview")).toHaveAttribute("data-preview-source", "new");
    expect(screen.getByTestId("entity-image-save")).toBeEnabled();
    expect(screen.queryByTestId("entity-image-error")).not.toBeInTheDocument();
    expect(onOpenChange).not.toHaveBeenCalled();
  });

  it("does not adopt another asset's logo that shares the display code", () => {
    entityImageRegistry.setIndex([
      {
        entityType: "asset",
        entityId: "asset-2",
        role: "logo",
        displayCode: "AAPL",
        sha256: "sha-2",
        updatedAt: "2026-09-02T00:00:00Z",
      },
    ] satisfies EntityImageSummary[]);
    renderDialog();

    expect(screen.getByText("Default")).toBeInTheDocument();
    expect(screen.queryByTestId("entity-image-reset")).not.toBeInTheDocument();
  });

  it("offers Reset for a custom logo and closes after resetting", async () => {
    entityImageRegistry.setIndex([
      {
        entityType: "asset",
        entityId: "asset-1",
        role: "logo",
        displayCode: "AAPL",
        sha256: "sha-1",
        updatedAt: "2026-09-02T00:00:00Z",
      },
    ] satisfies EntityImageSummary[]);
    resetLogoMutate.mockResolvedValue(undefined);
    const onOpenChange = renderDialog();

    expect(screen.getByText("Custom")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("entity-image-reset"));

    expect(resetLogoMutate).toHaveBeenCalledWith({
      entityType: "asset",
      entityId: "asset-1",
      role: "logo",
    });
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
  });

  it("stays open while a save runs, so its end can't close a dialog opened again", async () => {
    let finish: () => void = () => undefined;
    function useSlowSetLogo() {
      return useMutation({ mutationFn: () => new Promise<void>((resolve) => (finish = resolve)) });
    }
    hooks.useSetLogo = useSlowSetLogo;
    normalizeEntityImage.mockResolvedValue(normalized("READY"));
    const client = new QueryClient();
    const onOpenChange = vi.fn();
    render(
      <QueryClientProvider client={client}>
        <AssetLogoDialog open onOpenChange={onOpenChange} assetId="asset-1" symbol="AAPL" />
      </QueryClientProvider>,
    );
    selectFile();
    await waitFor(() => expect(screen.getByTestId("entity-image-save")).toBeEnabled());
    fireEvent.click(screen.getByTestId("entity-image-save"));
    await waitFor(() => expect(screen.getByTestId("entity-image-save")).toBeDisabled());

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onOpenChange).not.toHaveBeenCalled();

    act(() => finish());
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onOpenChange).toHaveBeenCalledTimes(2);
  });

  it("closes once a save ends while its phone screen is out of sight", async () => {
    // A phone screen kept under another one is a hidden <Activity>.
    let finish: () => void = () => undefined;
    function useSlowSetLogo() {
      return useMutation({ mutationFn: () => new Promise<void>((resolve) => (finish = resolve)) });
    }
    hooks.useSetLogo = useSlowSetLogo;
    normalizeEntityImage.mockResolvedValue(normalized("READY"));
    const onOpenChange = vi.fn();
    const client = new QueryClient();
    const view = (hidden: boolean) => (
      <QueryClientProvider client={client}>
        <Activity mode={hidden ? "hidden" : "visible"}>
          <AssetLogoDialog open onOpenChange={onOpenChange} assetId="asset-1" symbol="AAPL" />
        </Activity>
      </QueryClientProvider>
    );
    const saveStatus = () => client.getMutationCache().getAll()[0]?.state.status;
    const { rerender } = render(view(false));
    selectFile();
    await waitFor(() => expect(screen.getByTestId("entity-image-save")).toBeEnabled());
    fireEvent.click(screen.getByTestId("entity-image-save"));
    await waitFor(() => expect(saveStatus()).toBe("pending"));

    rerender(view(true));
    act(() => finish());
    await waitFor(() => expect(saveStatus()).toBe("success"));
    rerender(view(false));

    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
  });
});
