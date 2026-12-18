import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { FlowFrame, FlowIcon, FlowScreen } from "./flow-layout";

// Review finding: every step had its own height and layout, so the setup
// dialog kept changing size. The frame has one size and every step fills it.
it("keeps one frame size on desktop and fills the sheet on phones", () => {
  const { container, rerender } = render(
    <FlowFrame>
      <p>step</p>
    </FlowFrame>,
  );
  expect(container.firstElementChild).toHaveClass("min-h-136");

  rerender(
    <FlowFrame fill>
      <p>step</p>
    </FlowFrame>,
  );
  expect(container.firstElementChild).toHaveClass("flex-1");
  expect(container.firstElementChild).not.toHaveClass("min-h-136");
});

it("pins actions and the footnote to the bottom of the frame", () => {
  render(
    <FlowScreen
      title="Transferring your data"
      footnote="End-to-end encrypted."
      actions={<button type="button">Cancel</button>}
    />,
  );
  const footer = screen.getByRole("button", { name: "Cancel" }).parentElement;
  expect(footer).toHaveClass("mt-auto");
  expect(footer).toHaveTextContent("End-to-end encrypted.");
});

it("gives the working badge full hero room and overflow-visible icons so animated edges are not clipped", () => {
  const { container } = render(
    <FlowScreen title="Getting ready" icon={<FlowIcon kind="working" />} working />,
  );

  const spinner = container.querySelector('[data-slot="spinner"]');
  expect(spinner).toHaveClass("overflow-visible");

  // Outer motion container must span the full hero box (`size-32`) so the pulsing
  // `size-20` halo stays inside its composited bounds.
  const badgeOuter = spinner?.parentElement?.parentElement;
  expect(badgeOuter).toHaveClass("size-32");
});
