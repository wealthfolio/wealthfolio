import { updateCategory } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import type { TaxonomyCategory } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";
import { useUpdateCategory } from "./use-taxonomies";

vi.mock("@/adapters", () => ({ updateCategory: vi.fn() }));

/**
 * Allocations roll each category up to its top-level ancestor and carry its name
 * and colour, so an edit left them showing the old figures until they went stale.
 */
it("refetches portfolio allocations when a category is renamed or moved", async () => {
  const category = {
    id: "metals",
    taxonomyId: "custom_groups",
    parentId: "tech",
    name: "Metals",
    key: "metals",
    color: "#4385be",
    sortOrder: 0,
    createdAt: "",
    updatedAt: "",
  } as TaxonomyCategory;
  vi.mocked(updateCategory).mockResolvedValue(category);
  const queryClient = new QueryClient({ defaultOptions: { mutations: { retry: false } } });
  const invalidate = vi.spyOn(queryClient, "invalidateQueries");
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  const { result } = renderHook(() => useUpdateCategory(), { wrapper });

  await act(() => result.current.mutateAsync(category));

  expect(invalidate).toHaveBeenCalledWith({ queryKey: [QueryKeys.PORTFOLIO_ALLOCATIONS] });
});
