import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { SymbolSelectorMobile } from "./symbol-selector-mobile";

vi.mock("@/adapters", () => ({ searchTicker: () => Promise.resolve([]) }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));

describe("SymbolSelectorMobile custom asset form", () => {
  it("goes back to the search on Escape, keeping the sheet open", async () => {
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    render(
      <QueryClientProvider client={new QueryClient()}>
        <SymbolSelectorMobile open onOpenChange={onOpenChange} onSelect={vi.fn()} />
      </QueryClientProvider>,
    );
    await user.type(screen.getByPlaceholderText(/search/i), "ZZZ");
    await user.click(await screen.findByRole("button", { name: /Create custom asset/i }));
    expect(screen.queryByPlaceholderText(/search/i)).not.toBeInTheDocument();

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(await screen.findByPlaceholderText(/search/i)).toBeInTheDocument();
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
  });
});
