import { render, screen } from "@/test/render";
import { MemoryRouter } from "react-router-dom";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { MetricDisplay } from "./metric-display";

describe("MetricDisplay", () => {
  it("links unavailable metric reasons to the Health Center", () => {
    const reason =
      "TWR unavailable for 2025-11-02 because an external flow amount or transfer boundary is unknown.";

    render(
      <MemoryRouter>
        <MetricDisplay
          label="Time Weighted Return"
          infoText="Time-weighted return"
          emptyReason={reason}
        />
      </MemoryRouter>,
    );

    const link = screen.getByRole("link", {
      name: "Open Health Center for Time Weighted Return issue",
    });

    expect(link).toHaveAttribute("href", "/health");
    expect(link).toHaveAttribute("title", reason);
    expect(link).toHaveTextContent(reason);
  });

  it("keeps the tile's explanation trigger, info button and Health link apart", () => {
    const { container } = render(
      <MemoryRouter>
        <MetricDisplay
          label="Time Weighted Return"
          infoText="Time-weighted return"
          emptyReason="TWR unavailable"
        />
      </MemoryRouter>,
    );

    const controls = [...container.querySelectorAll("button, a, [role='button']")];
    for (const control of controls) {
      expect(control.querySelector("button, a, [role='button']")).toBeNull();
    }
    // The mobile tile trigger and the desktop info button share the same name.
    expect(
      screen.getAllByRole("button", { name: "More info about Time Weighted Return" }),
    ).toHaveLength(2);
  });

  it("opens the details from the whole tile, and keeps the info button on every screen", async () => {
    const onOpenDetails = vi.fn();
    render(
      <MemoryRouter>
        <MetricDisplay
          label="Volatility"
          infoText="How much it moves"
          value={0.12}
          onOpenDetails={onOpenDetails}
        />
      </MemoryRouter>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Volatility" }));
    expect(onOpenDetails).toHaveBeenCalledTimes(1);
    // The info button replaces the tile's mobile explanation trigger, not the details.
    const info = screen.getByRole("button", { name: "More info about Volatility" });
    expect(info).not.toHaveClass("hidden");
    await userEvent.click(info);
    expect(await screen.findByText("How much it moves")).toBeInTheDocument();
    expect(onOpenDetails).toHaveBeenCalledTimes(1);
  });

  it("gives a shortened percentage in full above its explanation", async () => {
    render(
      <MemoryRouter>
        <MetricDisplay label="TWR" infoText="Time-weighted return" value={2196} />
      </MemoryRouter>,
    );
    await userEvent.click(screen.getAllByRole("button", { name: "More info about TWR" })[0]);
    expect(await screen.findByRole("dialog")).toHaveTextContent("+219,600.00%Time-weighted return");
  });
});
