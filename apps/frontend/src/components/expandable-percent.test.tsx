import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ExpandablePercent } from "./expandable-percent";

describe("ExpandablePercent", () => {
  it("opens every digit of a shortened figure on a tap", async () => {
    const user = userEvent.setup();
    render(<ExpandablePercent value={2196} label="Total" signDisplay="exceptZero" />);

    const trigger = screen.getByRole("button", { name: "+219,600.00%" });
    expect(trigger).toHaveTextContent("+219.6K%");
    await user.click(trigger);
    expect(await screen.findByRole("dialog")).toHaveTextContent("Total+219,600.00%");
  });

  it("keeps the sentence around the figure", () => {
    const { container } = render(
      <>
        <ExpandablePercent value={2196} digits={0} around={(pct) => `Up ${pct} vs before`} />
        <ExpandablePercent value={0.5} digits={0} around={(pct) => `, then ${pct} more`} />
      </>,
    );
    expect(container).toHaveTextContent("Up 219.6K%219,600% vs before, then 50% more");
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it("leaves an ordinary figure as plain text", () => {
    const { container } = render(<ExpandablePercent value={0.125} />);
    expect(container).toHaveTextContent(/^12\.50%$/);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
