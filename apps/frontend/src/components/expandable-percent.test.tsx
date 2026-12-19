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

  it("leaves an ordinary figure as plain text", () => {
    const { container } = render(<ExpandablePercent value={0.125} />);
    expect(container).toHaveTextContent(/^12\.50%$/);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
