import { render, screen, waitFor } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { ImportTaxonomyMenu } from "./import-taxonomy-menu";

const file = () => new File(['{"name":"Regions"}'], "regions.json", { type: "application/json" });

it.each([
  ["Into this classification", "merge"],
  ["As a new classification", "new"],
])("reads the file chosen after %s", async (item, target) => {
  const user = userEvent.setup();
  const onImport = vi.fn();
  render(<ImportTaxonomyMenu canMerge onImport={onImport} />);

  await user.click(screen.getByRole("button", { name: "Import" }));
  await user.click(await screen.findByRole("menuitem", { name: item }));
  await user.upload(screen.getByTestId("taxonomy-import-file"), file());

  await waitFor(() => expect(onImport).toHaveBeenCalledWith(target, '{"name":"Regions"}'));
});

it("offers only a new classification where the one on screen takes no import", async () => {
  const user = userEvent.setup();
  render(<ImportTaxonomyMenu canMerge={false} onImport={vi.fn()} />);

  await user.click(screen.getByRole("button", { name: "Import" }));

  expect(await screen.findByRole("menuitem", { name: "As a new classification" })).toBeVisible();
  expect(screen.queryByRole("menuitem", { name: "Into this classification" })).toBeNull();
});
