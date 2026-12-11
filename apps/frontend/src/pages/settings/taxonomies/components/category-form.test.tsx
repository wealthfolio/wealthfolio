import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

import { BackendError } from "@/lib/backend-error";
import type { TaxonomyCategory } from "@/lib/types";
import { CategoryForm } from "./category-form";

const createCategory = vi.fn();
const updateCategory = vi.fn();
const toastError = vi.hoisted(() => vi.fn());

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: toastError } }));

vi.mock("@/hooks/use-taxonomies", () => ({
  useCreateCategory: () => ({ mutateAsync: createCategory, isPending: false }),
  useUpdateCategory: () => ({ mutateAsync: updateCategory, isPending: false }),
  useDeleteCategory: () => ({ mutateAsync: vi.fn(), isPending: false }),
}));

const category = (id: string, name: string, parentId: string | null = null): TaxonomyCategory => ({
  id,
  taxonomyId: "custom_groups",
  parentId,
  name,
  key: id,
  color: "#4385be",
  sortOrder: 0,
  createdAt: "",
  updatedAt: "",
});

// Three levels deep, so a move has a grandchild to exclude as well as a child.
const commodities = category("commodities", "Commodities");
const metals = category("metals", "Metals", "commodities");
const gold = category("gold", "Gold", "metals");
const tech = category("tech", "Technology");
const categories = [commodities, metals, gold, tech];

beforeEach(() => {
  createCategory.mockReset();
  updateCategory.mockReset();
  toastError.mockReset();
});

it("creates a category beneath the parent chosen for it", async () => {
  const user = userEvent.setup();
  render(<CategoryForm taxonomyId="custom_groups" categories={categories} onClose={vi.fn()} />);

  await user.type(screen.getByRole("textbox", { name: "Name" }), "Silver");
  await user.click(screen.getByRole("combobox", { name: "Parent category" }));
  await user.click(await screen.findByRole("option", { name: "Metals" }));
  await user.click(screen.getByRole("button", { name: /create category/i }));

  expect(createCategory).toHaveBeenCalledWith(
    expect.objectContaining({ parentId: "metals", name: "Silver" }),
  );
});

it("creates a top-level category when no parent is chosen", async () => {
  const user = userEvent.setup();
  render(<CategoryForm taxonomyId="custom_groups" categories={categories} onClose={vi.fn()} />);

  await user.type(screen.getByRole("textbox", { name: "Name" }), "Energy");
  await user.click(screen.getByRole("button", { name: /create category/i }));

  expect(createCategory).toHaveBeenCalledWith(expect.objectContaining({ parentId: null }));
});

it("moves a category, offering no parent from its own subtree", async () => {
  const user = userEvent.setup();
  render(
    <CategoryForm
      category={metals}
      taxonomyId="custom_groups"
      categories={categories}
      onClose={vi.fn()}
    />,
  );

  await user.click(screen.getByRole("combobox", { name: "Parent category" }));
  const offered = (await screen.findAllByRole("option")).map((o) => o.textContent);
  expect(offered).toEqual(["None (top level)", "Commodities", "Technology"]);

  await user.click(screen.getByRole("option", { name: "Technology" }));
  await user.click(screen.getByRole("button", { name: /save changes/i }));

  expect(updateCategory).toHaveBeenCalledWith(
    expect.objectContaining({ id: "metals", parentId: "tech" }),
  );
});

it("says why a move a target's weight refuses was not saved", async () => {
  const user = userEvent.setup();
  updateCategory.mockRejectedValue(new BackendError("WEIGHTED_CATEGORY_MOVE"));
  render(
    <CategoryForm
      category={tech}
      taxonomyId="custom_groups"
      categories={categories}
      onClose={vi.fn()}
    />,
  );

  await user.click(screen.getByRole("combobox", { name: "Parent category" }));
  await user.click(await screen.findByRole("option", { name: "Commodities" }));
  await user.click(screen.getByRole("button", { name: /save changes/i }));

  expect(toastError).toHaveBeenCalledWith(
    "An allocation target gives this category a share above 0%, so it must stay at the top level. Set its share to 0% first.",
  );
});

it("asks for a category's sub-categories to go before it can be deleted", async () => {
  const user = userEvent.setup();
  render(
    <CategoryForm
      category={metals}
      taxonomyId="custom_groups"
      categories={categories}
      onClose={vi.fn()}
    />,
  );

  await user.click(screen.getByRole("button", { name: /delete category/i }));

  expect(await screen.findByText("Move or delete its subcategories first.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Delete" })).toBeNull();
});

it("shows no parent picker in a taxonomy the user cannot edit", () => {
  render(
    <CategoryForm
      category={metals}
      taxonomyId="regions"
      isSystem
      categories={categories}
      onClose={vi.fn()}
    />,
  );

  expect(screen.queryByRole("combobox", { name: "Parent category" })).toBeNull();
});

it("keeps a parent's name in its own direction, in the list and once chosen", async () => {
  const user = userEvent.setup();
  render(
    <CategoryForm
      category={metals}
      taxonomyId="custom_groups"
      categories={categories}
      onClose={vi.fn()}
    />,
  );

  const picker = screen.getByRole("combobox", { name: "Parent category" });
  expect(picker.querySelector("bdi")).toHaveTextContent("Commodities");

  await user.click(picker);
  const option = await screen.findByRole("option", { name: "Technology" });
  expect(option.querySelector("bdi")).toHaveTextContent("Technology");
});
