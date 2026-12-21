import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { EntityImageRegistrySync } from "@/components/entity-image-registry-sync";
import { entityImageRegistry } from "@/lib/entity-image-registry";
import { QueryKeys } from "@/lib/query-keys";
import type { EntityImage, EntityImageSummary } from "@/lib/types";
import { render } from "@/test/render";
import { useEntityImageMutations } from "./use-entity-images";

const { adapters, toastMock } = vi.hoisted(() => ({
  adapters: {
    listEntityImages: vi.fn(),
    getEntityImage: vi.fn(),
    setEntityImage: vi.fn(),
    deleteEntityImage: vi.fn(),
    logger: { error: vi.fn() },
  },
  toastMock: vi.fn(),
}));

vi.mock("@/adapters", () => adapters);
vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({ toast: toastMock }));

const INDEX_KEY = [QueryKeys.ENTITY_IMAGE_INDEX];

const savedLogo: EntityImage = {
  id: "asset:a1:logo",
  entityType: "asset",
  entityId: "a1",
  role: "logo",
  mimeType: "image/png",
  dataBase64: "AAAA",
  sha256: "sha-new",
  width: 256,
  height: 256,
  createdAt: "2026-09-02T00:00:00Z",
  updatedAt: "2026-09-02T00:00:00Z",
};

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  return { queryClient, wrapper };
}

describe("useEntityImageMutations", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    entityImageRegistry.reset();
    adapters.listEntityImages.mockResolvedValue([]);
  });

  it("primes the registry, updates the index and toasts on save", async () => {
    adapters.setEntityImage.mockResolvedValue(savedLogo);
    const { queryClient, wrapper } = createWrapper();
    queryClient.setQueryData<EntityImageSummary[]>(INDEX_KEY, [
      {
        entityType: "asset",
        entityId: "other",
        role: "logo",
        displayCode: "MSFT",
        sha256: "sha-other",
        updatedAt: "2026-01-01T00:00:00Z",
      },
    ]);
    const { result } = renderHook(() => useEntityImageMutations(), { wrapper });

    await act(async () => {
      await result.current.setImage.mutateAsync({
        entityType: "asset",
        entityId: "a1",
        role: "logo",
        dataBase64: "AAAA",
        displayCode: "AAPL",
      });
    });

    expect(adapters.setEntityImage).toHaveBeenCalledWith("asset", "a1", "logo", "AAAA");
    expect(entityImageRegistry.getDataUri("sha-new")).toBe("data:image/png;base64,AAAA");
    const index = queryClient.getQueryData<EntityImageSummary[]>(INDEX_KEY);
    expect(index).toHaveLength(2);
    expect(index).toContainEqual({
      entityType: "asset",
      entityId: "a1",
      role: "logo",
      displayCode: "AAPL",
      sha256: "sha-new",
      updatedAt: savedLogo.updatedAt,
    });
    expect(toastMock).toHaveBeenCalledWith(expect.objectContaining({ variant: "success" }));
  });

  it("drops the index entry and toasts on reset", async () => {
    adapters.deleteEntityImage.mockResolvedValue(undefined);
    const { queryClient, wrapper } = createWrapper();
    queryClient.setQueryData<EntityImageSummary[]>(INDEX_KEY, [
      {
        entityType: "asset",
        entityId: "a1",
        role: "logo",
        displayCode: "AAPL",
        sha256: "sha-a1",
        updatedAt: "2026-01-01T00:00:00Z",
      },
    ]);
    const { result } = renderHook(() => useEntityImageMutations(), { wrapper });

    await act(async () => {
      await result.current.resetImage.mutateAsync({
        entityType: "asset",
        entityId: "a1",
        role: "logo",
      });
    });

    expect(adapters.deleteEntityImage).toHaveBeenCalledWith("asset", "a1", "logo");
    expect(queryClient.getQueryData<EntityImageSummary[]>(INDEX_KEY)).toEqual([]);
    expect(toastMock).toHaveBeenCalledWith(expect.objectContaining({ variant: "success" }));
  });

  it("logs and shows a destructive toast when the backend rejects the upload", async () => {
    adapters.setEntityImage.mockRejectedValue(new Error("image exceeds 150 KB"));
    const { wrapper } = createWrapper();
    const { result } = renderHook(() => useEntityImageMutations(), { wrapper });

    await act(async () => {
      await result.current.setImage
        .mutateAsync({ entityType: "goal", entityId: "g1", role: "cover", dataBase64: "AAAA" })
        .catch(() => {
          // expected
        });
    });

    expect(adapters.logger.error).toHaveBeenCalled();
    expect(toastMock).toHaveBeenCalledWith(
      expect.objectContaining({ variant: "destructive", description: "image exceeds 150 KB" }),
    );
  });
});

describe("EntityImageRegistrySync", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    entityImageRegistry.reset();
  });

  it("feeds the fetched index into the registry and resets on unmount", async () => {
    adapters.listEntityImages.mockResolvedValue([
      {
        entityType: "asset",
        entityId: "a1",
        role: "logo",
        displayCode: "AAPL",
        sha256: "sha-a1",
        updatedAt: "2026-01-01T00:00:00Z",
      },
    ] satisfies EntityImageSummary[]);
    const { wrapper } = createWrapper();

    const view = render(<EntityImageRegistrySync />, { wrapper });

    await waitFor(() => expect(entityImageRegistry.resolve({ assetId: "a1" })).toBeDefined());

    view.unmount();
    expect(entityImageRegistry.resolve({ assetId: "a1" })).toBeUndefined();
  });
});
