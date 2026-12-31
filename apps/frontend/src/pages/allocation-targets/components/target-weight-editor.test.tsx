import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import type { TaxonomyCategory } from "@/lib/types";
import { TargetWeightEditor } from "./target-weight-editor";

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

it("edits a category that was added after the target was saved", async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <TargetWeightEditor
      categories={[category("commodities", "Commodities"), category("gold", "Gold", "commodities")]}
      // Saved before Gold existed, so it carries no weight for it.
      weights={[{ categoryId: "commodities", targetBps: 10000, isLocked: false }]}
      colorByCategory={new Map()}
      bandType="absolute"
      driftBandBps={100}
      relativeFactorBps={2000}
      onChange={onChange}
    />,
  );

  await user.click(screen.getAllByTitle("Edit target")[1]);
  const input = screen.getByRole("textbox", { name: /Gold/ });
  await user.clear(input);
  await user.type(input, "25");
  await user.tab();

  expect(onChange).toHaveBeenLastCalledWith(
    expect.arrayContaining([
      expect.objectContaining({ categoryId: "gold", targetBps: 2500 }),
      expect.objectContaining({ categoryId: "commodities", targetBps: 7500 }),
    ]),
  );
});
