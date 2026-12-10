import { act, render, screen } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const post = vi.hoisted(() => vi.fn<(addonId: string, query: string) => Promise<boolean>>());

vi.mock("@/adapters", () => ({
  isTauri: false,
  isWeb: true,
  postAddonRedirectCallback: post,
  registerAddonRedirectFlow: vi.fn(),
  pollAddonRedirectFlow: vi.fn(),
  releaseAddonRedirectFlow: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const CODE = "very-secret-code";
const STATE = "state-0123456789abcdef";

// The page reads the address once per load: reload its module for each test.
async function renderPage(path: string) {
  window.history.replaceState(null, "", path);
  vi.resetModules();
  const { AddonCallbackPage } = await import("./addon-callback-page");
  await act(async () => {
    render(
      <StrictMode>
        <AddonCallbackPage />
      </StrictMode>,
    );
  });
}

describe("AddonCallbackPage", () => {
  beforeEach(() => {
    post.mockResolvedValue(true);
  });

  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, "", "/");
  });

  it("posts the callback once, removes it from the address bar, and says to go back", async () => {
    await renderPage(`/addon-callback/bank-addon?code=${CODE}&state=${STATE}`);

    expect(post).toHaveBeenCalledExactlyOnceWith("bank-addon", `code=${CODE}&state=${STATE}`);
    expect(window.location.pathname).toBe("/addon-callback/bank-addon");
    expect(window.location.search).toBe("");
    expect(await screen.findByText("common:addon_callback_done_title")).toBeTruthy();
    expect(document.body.textContent).not.toContain(CODE);
    expect(document.body.textContent).not.toContain(STATE);
  });

  it("shows the same refusal whatever the reason, without the callback", async () => {
    post.mockResolvedValueOnce(false);
    await renderPage(`/addon-callback/bank-addon?code=${CODE}&state=${STATE}`);
    expect(await screen.findByText("common:addon_callback_expired_title")).toBeTruthy();

    post.mockRejectedValueOnce(new Error(`network error for ${STATE}`));
    document.body.innerHTML = "";
    await renderPage(`/addon-callback/bank-addon?code=${CODE}&state=${STATE}`);
    expect(await screen.findByText("common:addon_callback_expired_title")).toBeTruthy();
    expect(document.body.textContent).not.toContain(STATE);
  });

  it("posts nothing without a query string or a valid addon id", async () => {
    await renderPage("/addon-callback/bank-addon");
    expect(await screen.findByText("common:addon_callback_expired_title")).toBeTruthy();

    document.body.innerHTML = "";
    const { isAddonCallbackPage } = await import("./addon-callback-page");
    expect(isAddonCallbackPage("/addon-callback/bank-addon")).toBe(true);
    expect(isAddonCallbackPage("/addon-callback/Bank")).toBe(false);
    expect(isAddonCallbackPage("/addon-callback/../settings")).toBe(false);
    expect(isAddonCallbackPage("/addons/bank-addon")).toBe(false);
    expect(post).not.toHaveBeenCalled();
  });
});
