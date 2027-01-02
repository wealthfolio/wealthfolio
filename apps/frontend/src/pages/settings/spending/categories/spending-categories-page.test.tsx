import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";
import { Activity } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import i18n from "i18next";
import zhCommon from "@/i18n/locales/zh/common.json";
import zhTaxonomies from "@/i18n/locales/zh/taxonomies.json";
import zhSettings from "@/i18n/locales/zh/settings.json";
import type { CategoryNode } from "@/features/spending/components/category-item";
import SpendingCategoriesPage from "./spending-categories-page";

const mocks = vi.hoisted(() => ({
  category: { id: "food", name: "Food" },
  saveSettings: vi.fn(),
  settingsLoading: false,
  create:
    vi.fn<(category: { key: string; name: string; parentId: string | null }) => Promise<void>>(),
  name: "Travel",
  remove: vi.fn<(input: { taxonomyId: string; categoryId: string }) => Promise<void>>(),
  toast: { success: vi.fn(), error: vi.fn() },
}));

vi.mock("@/features/spending/adapters/category-merge", () => ({
  reviewCategoryMerge: vi.fn(async () => ({
    source: mocks.category,
    references: { automaticBudgetLinks: 0 },
    destinations: [],
    destinationId: null,
    revision: "reviewed",
    targets: [],
  })),
  mergeCategory: vi.fn(),
}));

vi.mock("sonner", () => ({ toast: mocks.toast }));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({
    isEnabled: true,
    isLoading: mocks.settingsLoading,
    excludedCategoryIds: ["income_sources"],
    excludedIncomeCategoryIds: ["food"],
  }),
  useSpendingSettingsMutation: () => ({
    mutateAsync: mocks.saveSettings,
    isPending: false,
  }),
}));
vi.mock("@/features/spending/hooks/use-budget", () => ({
  useBudget: () => ({ data: undefined }),
}));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: (taxonomyId: string) => ({
    data: {
      categories:
        taxonomyId === "spending_categories"
          ? [
              {
                ...mocks.category,
                taxonomyId,
                key: "food",
                parentId: null,
                sortOrder: 0,
              },
              {
                id: "travel",
                taxonomyId,
                name: "Travel",
                key: "travel",
                parentId: null,
                sortOrder: 1,
              },
              {
                id: "misc",
                taxonomyId,
                name: "Misc",
                key: "misc",
                parentId: "food",
                sortOrder: 0,
              },
              {
                id: "misc-two",
                taxonomyId,
                name: "Misc",
                key: "misc_2",
                parentId: "food",
                sortOrder: 1,
              },
            ]
          : [
              {
                id: taxonomyId,
                taxonomyId,
                name: taxonomyId,
                key: taxonomyId,
                parentId: null,
                sortOrder: 0,
              },
            ],
    },
    isLoading: false,
  }),
  useCreateCategory: () => useMutation({ mutationFn: mocks.create }),
  useUpdateCategory: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useDeleteCategory: () => useMutation({ mutationFn: mocks.remove }),
}));
// The modal's form and the row's confirmed delete, reduced to their actions.
vi.mock("@/features/spending/components/category-edit-modal", () => ({
  CategoryEditModal: ({
    open,
    onSave,
    showExcludeToggle,
  }: {
    open: boolean;
    showExcludeToggle: boolean;
    onSave: (values: object) => void;
  }) =>
    open ? (
      <div role="dialog">
        {showExcludeToggle && (
          <button onClick={() => onSave({ name: mocks.name, excluded: true })}>Exclude</button>
        )}
        <button type="button" onClick={() => onSave({ name: mocks.name })}>
          Save category
        </button>
      </div>
    ) : null,
}));
vi.mock("@/features/spending/components/category-item", () => ({
  CategoryItem: ({
    category,
    onEdit,
    onDelete,
    onAddSubcategory,
  }: {
    category: CategoryNode;
    onEdit: (category: CategoryNode) => void;
    onDelete: (category: CategoryNode) => void;
    onAddSubcategory: (category: CategoryNode) => void;
  }) => (
    <>
      <button type="button" onClick={() => onEdit(category)}>
        Edit {category.name}
      </button>
      <button type="button" onClick={() => onDelete(category)}>
        Delete {category.name}
      </button>
      <button type="button" onClick={() => onAddSubcategory(category)}>
        Add under {category.name}
      </button>
    </>
  ),
}));

beforeEach(() => {
  vi.clearAllMocks();
  mocks.settingsLoading = false;
  mocks.name = "Travel";
  mocks.category = { id: "food", name: "Food" };
});
afterEach(async () => {
  await i18n.changeLanguage("en");
});

// On a phone, a screen kept under another one is a hidden <Activity>.
function renderKept(url = "/") {
  const client = new QueryClient();
  const page = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[url]}>
        <Activity mode={hidden ? "hidden" : "visible"}>
          <SpendingCategoriesPage />
        </Activity>
      </MemoryRouter>
    </QueryClientProvider>
  );
  const view = render(page(false));
  return {
    status: () => client.getMutationCache().getAll()[0]?.state.status,
    hide: () => view.rerender(page(true)),
    show: () => view.rerender(page(false)),
  };
}

it("closes a new category once its save ends while the screen is out of sight", async () => {
  // Left open, the same form would create the category again.
  let finish: () => void = () => undefined;
  mocks.create.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
  const kept = renderKept();
  fireEvent.click(screen.getAllByRole("button", { name: "Add category" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save category" }));
  await waitFor(() => expect(kept.status()).toBe("pending"));

  kept.hide();
  act(() => finish());
  await waitFor(() => expect(kept.status()).toBe("success"));
  kept.show();

  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.toast.success).toHaveBeenCalledWith("Category created.");
});

it("reports a delete that fails while the screen is out of sight", async () => {
  let fail: () => void = () => undefined;
  mocks.remove.mockReturnValue(
    new Promise<void>((_, reject) => (fail = () => reject(new Error()))),
  );
  const kept = renderKept();
  fireEvent.click(screen.getByRole("button", { name: "Delete Food" }));
  const confirm = await screen.findByRole("button", { name: i18n.t("common:delete") });
  await waitFor(() => expect(confirm).toBeEnabled());
  fireEvent.click(confirm);
  await waitFor(() => expect(kept.status()).toBe("pending"));

  kept.hide();
  act(() => fail());
  await waitFor(() => expect(kept.status()).toBe("error"));
  kept.show();

  await waitFor(() => expect(mocks.toast.error).toHaveBeenCalledWith("Failed to delete category."));
});

it.each([
  [
    "web adapter",
    new Error(
      "Unique constraint violation: A category with this key already exists in the taxonomy",
    ),
  ],
  [
    "Tauri adapter",
    "Failed to create category: A category with this key already exists in the taxonomy",
  ],
])("shows the duplicate-key reason for the %s", async (_runtime, error) => {
  mocks.create.mockRejectedValue(error);
  renderKept();
  fireEvent.click(screen.getAllByRole("button", { name: "Add category" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save category" }));
  await waitFor(() =>
    expect(mocks.toast.error).toHaveBeenCalledWith(
      "Another category uses this key. Try a different name.",
    ),
  );
});

it("keeps the generic toast for other create failures", async () => {
  mocks.create.mockRejectedValue(new Error("Unexpected storage error"));
  renderKept();
  fireEvent.click(screen.getAllByRole("button", { name: "Add category" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save category" }));
  await waitFor(() => expect(mocks.toast.error).toHaveBeenCalledWith("Failed to create category."));
});

it.each([
  ["Food", "food_2"],
  ["Misc", "misc_3"],
])("creates a %s subcategory with a unique internal key", async (name, key) => {
  mocks.name = name;
  mocks.create.mockResolvedValue(undefined);
  renderKept();
  fireEvent.click(screen.getByRole("button", { name: "Add under Travel" }));
  fireEvent.click(screen.getByRole("button", { name: "Save category" }));
  await waitFor(() =>
    expect(mocks.create).toHaveBeenCalledWith(
      expect.objectContaining({ name, key, parentId: "travel" }),
      expect.anything(),
    ),
  );
});

it.each([
  ["Food & Dining", "食品与餐饮"],
  ["My dining", "My dining"],
])("reports a hidden-screen delete with the display name for %s", async (name, label) => {
  i18n.addResourceBundle("zh", "common", zhCommon);
  i18n.addResourceBundle("zh", "taxonomies", zhTaxonomies);
  i18n.addResourceBundle("zh", "settings", zhSettings);
  await i18n.changeLanguage("zh");
  mocks.category = { id: "cat_food", name };
  let finish: () => void = () => undefined;
  mocks.remove.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
  const kept = renderKept();
  fireEvent.click(screen.getByRole("button", { name: `Delete ${name}` }));
  const confirm = await screen.findByRole("button", { name: i18n.t("common:delete") });
  await waitFor(() => expect(confirm).toBeEnabled());
  fireEvent.click(confirm);
  await waitFor(() => expect(kept.status()).toBe("pending"));

  kept.hide();
  act(() => finish());
  await waitFor(() => expect(kept.status()).toBe("success"));
  kept.show();

  expect(mocks.remove.mock.calls[0][0]).toEqual({
    taxonomyId: "spending_categories",
    categoryId: "cat_food",
  });
  expect(mocks.toast.success).toHaveBeenCalledWith(
    i18n.t("settings:spending.categories.deleted", { name: label }),
  );
});

it.each([
  ["income", "income_sources", { excludedIncomeCategoryIds: ["food", "income_sources"] }],
  ["expense", "Food", { excludedCategoryIds: ["income_sources", "food"] }],
])("allows %s exclusions", async (tab, name, expected) => {
  renderKept("/?tab=" + tab);
  fireEvent.click(screen.getByRole("button", { name: "Edit " + name }));
  fireEvent.click(screen.getByRole("button", { name: "Exclude" }));
  await waitFor(() => expect(mocks.saveSettings).toHaveBeenCalledWith(expected));
});

it("keeps savings outside category exclusions", () => {
  renderKept("/?tab=savings");
  fireEvent.click(screen.getByRole("button", { name: "Edit savings_categories" }));
  expect(screen.queryByRole("button", { name: "Exclude" })).not.toBeInTheDocument();
});

it("waits for saved exclusions before allowing income edits", async () => {
  mocks.settingsLoading = true;
  const page = renderKept("/?tab=income");
  const edit = { name: "Edit income_sources" };
  expect(screen.queryByRole("button", edit)).not.toBeInTheDocument();
  mocks.settingsLoading = false;
  page.show();
  fireEvent.click(screen.getByRole("button", edit));
  fireEvent.click(screen.getByRole("button", { name: "Exclude" }));
  await waitFor(() =>
    expect(mocks.saveSettings).toHaveBeenCalledWith({
      excludedIncomeCategoryIds: ["food", "income_sources"],
    }),
  );
});
