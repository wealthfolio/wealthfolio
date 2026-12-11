import { render, screen, within } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { DirectionProvider } from "@wealthfolio/ui/components/ui/direction";
import { expect, it, vi } from "vitest";

import { CATEGORY_ICON_NAMES } from "../lib/category-icons";
import { IconPicker } from "./icon-picker";

const icon = (name: string) =>
  within(screen.getByRole("group", { name: "Choose an icon" })).getByRole("button", { name });

it("gives the icon grid a single Tab stop", async () => {
  const user = userEvent.setup();
  render(<IconPicker value="Home" onChange={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Home" }));

  await user.tab();
  expect(icon("Home")).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Clear icon" })).toHaveFocus();
});

it("moves focus with the arrow keys without changing the selection", async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(<IconPicker value="Home" onChange={onChange} />);
  await user.click(screen.getByRole("button", { name: "Home" }));
  const home = CATEGORY_ICON_NAMES.indexOf("Home");

  await user.tab();
  await user.keyboard("{ArrowRight}");
  expect(icon(CATEGORY_ICON_NAMES[home + 1])).toHaveFocus();
  await user.keyboard("{ArrowDown}");
  expect(icon(CATEGORY_ICON_NAMES[home + 9])).toHaveFocus();
  await user.keyboard("{ArrowUp}{ArrowLeft}");
  expect(icon("Home")).toHaveFocus();
  expect(onChange).not.toHaveBeenCalled();

  await user.keyboard("{ArrowRight}{Enter}");
  expect(onChange).toHaveBeenCalledWith(CATEGORY_ICON_NAMES[home + 1]);
});

it("keeps the selected icon when it is chosen again", async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(<IconPicker value="Car" onChange={onChange} />);
  await user.click(screen.getByRole("button", { name: "Car" }));

  await user.tab();
  expect(icon("Car")).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(onChange).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("swaps left and right in RTL", async () => {
  const user = userEvent.setup();
  render(
    <DirectionProvider direction="rtl">
      <IconPicker value={null} onChange={vi.fn()} />
    </DirectionProvider>,
  );
  await user.click(screen.getByRole("button", { name: "Choose an icon" }));

  await user.tab();
  await user.keyboard("{ArrowLeft}");
  expect(icon(CATEGORY_ICON_NAMES[1])).toHaveFocus();
});

it("starts a search at its first match, even when the selected icon matches", async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(<IconPicker value="Carrot" onChange={onChange} />);
  await user.click(screen.getByRole("button", { name: "Carrot" }));
  await user.tab();
  await user.keyboard("{ArrowDown}");

  await user.click(screen.getByPlaceholderText("Search icons..."));
  await user.keyboard("car");
  await user.tab();
  expect(icon("Car")).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(onChange).toHaveBeenCalledWith("Car");
});

it("puts the Tab stop back on the selected icon when reopened", async () => {
  const user = userEvent.setup();
  render(<IconPicker value="Home" onChange={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Home" }));
  await user.tab();
  await user.keyboard("{ArrowRight}{Escape}");

  await user.click(screen.getByRole("button", { name: "Home" }));
  await user.tab();
  expect(icon("Home")).toHaveFocus();
});
