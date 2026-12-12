import { updateSettings } from "@/adapters";
import type { Settings } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AutoUpdateSettings } from "./auto-update-settings";

vi.mock("@/adapters", () => ({ updateSettings: vi.fn() }));

// The settings as this page last read them: a rate of 6.5%, which a save still
// on its way has just removed.
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "USD", autoUpdateCheckEnabled: true, riskFreeRatePercent: "6.5" },
  }),
}));

describe("AutoUpdateSettings", () => {
  it("saves only the switch, so a rate saved since the settings were read stays", async () => {
    // The server has already saved none; its reply has not reached the page.
    const stored: Partial<Settings> = {
      baseCurrency: "USD",
      autoUpdateCheckEnabled: true,
      riskFreeRatePercent: "",
    };
    // As the server does, it writes the fields sent and leaves the rest.
    vi.mocked(updateSettings).mockImplementation(async (update) => {
      for (const [key, value] of Object.entries(update)) {
        if (value !== undefined) Object.assign(stored, { [key]: value });
      }
      return stored as Settings;
    });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <AutoUpdateSettings />
      </QueryClientProvider>,
    );

    await userEvent.click(screen.getByRole("switch", { name: "Enable automatic update checks" }));

    await waitFor(() => expect(updateSettings).toHaveBeenCalledOnce());
    expect(stored).toEqual({
      baseCurrency: "USD",
      autoUpdateCheckEnabled: false,
      riskFreeRatePercent: "",
    });
    expect(vi.mocked(updateSettings).mock.calls[0]?.[0]).toEqual({ autoUpdateCheckEnabled: false });
  });
});
