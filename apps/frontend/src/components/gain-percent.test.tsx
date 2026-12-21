import { render, screen, waitFor } from "@/test/render";
import { FormattingProvider, GainPercent } from "@wealthfolio/ui";
import { describe, expect, it } from "vitest";

describe("GainPercent", () => {
  it("shortens a very large return but gives hover and screen readers every digit", () => {
    const { container } = render(<GainPercent value={2196} />);

    const shown = container.querySelector("[aria-hidden]");
    expect(shown).toHaveTextContent("+219.6K%");
    expect(screen.getByText("+219,600.00%")).toHaveClass("sr-only");
    expect(shown?.parentElement).toHaveAttribute("title", "+219,600.00%");
  });

  it("writes every digit when asked to", () => {
    const { container } = render(<GainPercent value={2196} full />);
    expect(container).toHaveTextContent(/^\+219,600\.00%$/);
  });

  it("leaves an ordinary return as plain text", () => {
    const { container } = render(<GainPercent value={51.1492} />);
    expect(container).toHaveTextContent(/^\+5,114\.92%$/);
    expect(container.querySelector("[title]")).toBeNull();
  });

  it("shows scientific notation as text, which the animated number cannot draw", async () => {
    const { container } = render(
      <>
        <GainPercent value={2.33e13} animated />
        <GainPercent value={0.5} animated />
      </>,
    );
    // The ordinary figure animates once the component has loaded; the other stays text.
    await waitFor(() => expect(container.querySelectorAll("number-flow-react")).toHaveLength(1));
    expect(container.querySelector(".amount [aria-hidden]")).toHaveTextContent("+2.33E15%");
  });

  it("animates an ordinary or compact return", async () => {
    const { container } = render(
      <>
        <GainPercent value={0.125} animated />
        <GainPercent value={2196} animated />
      </>,
    );
    await waitFor(() => expect(container.querySelectorAll("number-flow-react")).toHaveLength(2));
  });

  // ar-EG writes its own digits; ar-AE writes 0-9 with an Arabic unit.
  it.each([
    ["ar-EG", 0.125, "١٢٫٥٠"],
    ["ar-AE", 4_826_808, "482.68 مليون"],
  ])("shows %s figures the animated number would garble as text", async (locale, value, shown) => {
    const { container } = render(
      <FormattingProvider locale={locale} timezone="UTC">
        <GainPercent value={value} animated />
        <FormattingProvider locale="en-US" timezone="UTC">
          <GainPercent value={0.5} animated />
        </FormattingProvider>
      </FormattingProvider>,
    );
    await waitFor(() => expect(container.querySelector("number-flow-react")).not.toBeNull());
    const figure = container.querySelector(".amount");
    expect(figure).toHaveTextContent(shown);
    expect(figure?.querySelector("number-flow-react")).toBeNull();
  });
});
