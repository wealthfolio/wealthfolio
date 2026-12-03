import { render, screen, fireEvent } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { DateRangeFilter } from "./date-range-filter";

// Role queries scan the open calendar, so on shared CI runners a test can
// exceed the default 5s.
describe("DateRangeFilter", { timeout: 15_000 }, () => {
  it("shows and clears to-only ranges", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <DateRangeFilter value={{ from: undefined, to: new Date(2026, 5, 4) }} onChange={onChange} />,
    );

    expect(screen.getByText("Until Jun 4, 2026")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(onChange).toHaveBeenCalledWith(undefined);
  });

  it("opens on the months, where one click filters a whole month", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<DateRangeFilter value={undefined} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("button", { name: /^\d{4}\s*Choose year$/ }));
    await user.click(screen.getByRole("button", { name: "Previous decade" }));
    await user.click(screen.getByRole("button", { name: "2018" }));
    await user.click(screen.getByRole("button", { name: "March 2018" }));
    expect(onChange).toHaveBeenCalledWith({
      from: new Date(2018, 2, 1),
      to: new Date(2018, 2, 31),
    });
  });

  it("keeps a custom range with its start only", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<DateRangeFilter value={undefined} onChange={onChange} />);

    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("button", { name: "Choose custom dates" }));
    fireEvent.change(screen.getByLabelText("Start date"), { target: { value: "2025-06-10" } });
    expect(onChange).toHaveBeenCalledWith({ from: new Date(2025, 5, 10), to: undefined });
  });
});
