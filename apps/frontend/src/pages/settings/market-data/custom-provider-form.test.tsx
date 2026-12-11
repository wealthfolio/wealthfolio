import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import en from "@/i18n/locales/en/common.json";
import fr from "@/i18n/locales/fr/common.json";
import ar from "@/i18n/locales/ar/common.json";
import enSettings from "@/i18n/locales/en/settings.json";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Asset } from "@/lib/types";
import type {
  CustomProviderWithSources,
  NewCustomProvider,
  TestSourceRequest,
  TestSourceResult,
} from "@/lib/types/custom-provider";
import { CustomProviderForm } from "./custom-provider-form";

const createProvider = vi.fn();
const updateProvider = vi.fn();
const testSource = vi.fn();

function setInputValue(input: HTMLElement, value: string) {
  fireEvent.change(input, { target: { value } });
}

vi.mock("@wealthfolio/ui", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@wealthfolio/ui")>()),
  Dialog: ({ open, children }: { open: boolean; children: ReactNode }) =>
    open ? <div>{children}</div> : null,
  DialogContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  DialogDescription: ({ children, ...props }: { children: ReactNode }) => (
    <p {...props}>{children}</p>
  ),
  DialogTitle: ({ children, ...props }: { children: ReactNode }) => <h2 {...props}>{children}</h2>,
}));

vi.mock("@/adapters", () => ({
  openUrlInBrowser: vi.fn(),
}));

vi.mock("@/hooks/use-custom-providers", () => ({
  useCreateCustomProvider: () => ({
    mutateAsync: createProvider,
    isPending: false,
  }),
  useUpdateCustomProvider: () => ({
    mutateAsync: updateProvider,
    isPending: false,
  }),
  useTestCustomProviderSource: () => ({
    mutate: testSource,
    isPending: false,
  }),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { timezone: "UTC" },
  }),
}));

describe("CustomProviderForm", () => {
  beforeEach(() => {
    createProvider.mockReset();
    updateProvider.mockReset();
    testSource.mockReset();
  });

  it.each(["fetch", "verification"])(
    "translates retained %s transport failures when the language changes",
    async (flow) => {
      const i18n = createInstance();
      await i18n.init({
        lng: "en",
        fallbackLng: "en",
        resources: {
          en: { common: en, settings: enSettings },
          fr: { common: fr },
          ar: { common: ar },
        },
      });
      const failure = {
        success: false,
        errorCode: "provider_unavailable",
        error: "FAKE-KEY-2531 /private/portfolio.db",
      };
      testSource.mockImplementation((_request, callbacks) => callbacks.onSuccess(failure));
      if (flow === "verification") {
        testSource.mockImplementationOnce((_request, callbacks) =>
          callbacks.onSuccess({ success: true, rawResponse: '{"price":42}' }),
        );
      }
      render(
        <I18nextProvider i18n={i18n}>
          <CustomProviderForm open onOpenChange={vi.fn()} />
        </I18nextProvider>,
      );
      setInputValue(screen.getByLabelText(/url template/i), "https://example.test/quotes");
      setInputValue(screen.getByPlaceholderText("e.g. AAPL"), "AAPL");
      fireEvent.click(screen.getByRole("button", { name: /^fetch$/i }));
      if (flow === "verification") {
        fireEvent.click((await screen.findByText('"price"')).closest('[role="button"]')!);
        await waitFor(() => expect(testSource).toHaveBeenCalledTimes(2));
      }
      expect(await screen.findByText(en.backendErrors.providerUnavailable)).toBeInTheDocument();
      await act(() => i18n.changeLanguage("fr"));
      expect(screen.getByText(fr.backendErrors.providerUnavailable)).toBeInTheDocument();
      await act(() => i18n.changeLanguage("ar"));
      expect(i18n.dir()).toBe("rtl");
      expect(screen.getByText(ar.backendErrors.providerUnavailable)).toBeInTheDocument();
      expect(document.body.textContent).not.toContain("FAKE-KEY");
      expect(document.body.textContent).not.toContain("/private");
      expect(testSource).toHaveBeenCalledTimes(flow === "fetch" ? 1 : 2);
    },
  );

  it("keeps latest and historical source values separate while switching tabs", async () => {
    const user = userEvent.setup();

    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /both/i }));

    const urlInput = () => screen.getByLabelText(/url template/i);
    const pricePathInput = () => screen.getByPlaceholderText("$.data.price");

    setInputValue(urlInput(), "https://latest.example.com/price/{SYMBOL}");
    setInputValue(pricePathInput(), "$.price");

    await user.click(screen.getByRole("button", { name: /historical/i }));

    setInputValue(urlInput(), "https://history.example.com/prices/{SYMBOL}");
    setInputValue(pricePathInput(), "$[*].adj_close");

    await user.click(screen.getByRole("button", { name: /latest price/i }));
    expect(urlInput()).toHaveValue("https://latest.example.com/price/{SYMBOL}");
    expect(pricePathInput()).toHaveValue("$.price");

    await user.click(screen.getByRole("button", { name: /historical/i }));
    expect(urlInput()).toHaveValue("https://history.example.com/prices/{SYMBOL}");
    expect(pricePathInput()).toHaveValue("$[*].adj_close");

    const createButton = screen.getByRole("button", { name: /create provider/i });
    fireEvent.submit(createButton.closest("form")!);

    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const payload = createProvider.mock.calls[0][0] as NewCustomProvider;

    expect(payload.sources).toEqual([
      expect.objectContaining({
        kind: "latest",
        url: "https://latest.example.com/price/{SYMBOL}",
        pricePath: "$.price",
      }),
      expect.objectContaining({
        kind: "historical",
        url: "https://history.example.com/prices/{SYMBOL}",
        pricePath: "$[*].adj_close",
      }),
    ]);
  }, 10_000);

  it("keeps the public-only policy for both preview requests", async () => {
    const provider: CustomProviderWithSources = {
      id: "fund",
      name: "Fund",
      description: "",
      enabled: true,
      priority: 50,
      useAsFallback: false,
      sources: [
        {
          id: "fund:latest",
          providerId: "fund",
          kind: "latest",
          format: "json",
          url: "https://funds.example.com/nav",
          pricePath: "$.price",
          publicOnly: true,
        },
      ],
    };
    testSource.mockImplementationOnce(
      (_request: TestSourceRequest, callbacks: { onSuccess: (result: TestSourceResult) => void }) =>
        callbacks.onSuccess({ success: true, rawResponse: '{"price":42}' }),
    );
    render(<CustomProviderForm open onOpenChange={vi.fn()} provider={provider} />);

    setInputValue(screen.getByPlaceholderText("e.g. AAPL"), "AAPL");
    fireEvent.click(screen.getByRole("button", { name: /^fetch$/i }));
    fireEvent.click((await screen.findByText('"price"')).closest('[role="button"]')!);
    await waitFor(() => expect(testSource).toHaveBeenCalledTimes(2));

    for (const [request] of testSource.mock.calls) {
      expect(request).toMatchObject({ publicOnly: true });
    }
  });

  it("shows body-only identity inputs and passes them to the source tester", async () => {
    const user = userEvent.setup();

    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    setInputValue(screen.getByLabelText(/url template/i), "https://example.test/quotes");
    await user.selectOptions(screen.getByLabelText(/http method/i), "POST");
    setInputValue(screen.getByLabelText(/request body/i), '{"isin":"{ISIN}","mic":"{MIC}"}');

    setInputValue(screen.getByPlaceholderText("e.g. AAPL"), "AAPL");
    setInputValue(screen.getByPlaceholderText("US0378331005"), "US5949181045");
    setInputValue(screen.getByPlaceholderText("XLON"), "XNAS");
    await user.click(screen.getByRole("button", { name: /^fetch$/i }));

    expect(testSource).toHaveBeenCalledWith(
      expect.objectContaining({
        url: "https://example.test/quotes",
        body: '{"isin":"{ISIN}","mic":"{MIC}"}',
        symbol: "AAPL",
        isin: "US5949181045",
        mic: "XNAS",
      }),
      expect.any(Object),
    );
  });

  it("resets POST state when applying a quick-start template", async () => {
    const user = userEvent.setup();

    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    await user.selectOptions(screen.getByLabelText(/http method/i), "POST");
    setInputValue(screen.getByLabelText(/request body/i), '{"symbol":"{SYMBOL}"}');

    await user.click(screen.getByRole("button", { name: /coingecko/i }));

    expect(screen.getByLabelText(/http method/i)).toHaveValue("GET");
    expect(screen.queryByLabelText(/request body/i)).not.toBeInTheDocument();
  });

  it("applies the method and body of a POST quick-start template", async () => {
    const user = userEvent.setup();

    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /tmx money/i }));

    expect(screen.getByLabelText(/http method/i)).toHaveValue("POST");
    const body = (screen.getByLabelText(/request body/i) as HTMLTextAreaElement).value;
    expect(JSON.parse(body).variables.symbol).toBe("{SYMBOL}");

    await user.click(screen.getByRole("button", { name: /^fetch$/i }));

    expect(testSource).toHaveBeenCalledWith(
      expect.objectContaining({
        url: "https://app-money.tmx.com/graphql",
        method: "POST",
        body,
        symbol: "RBF556",
      }),
      expect.any(Object),
    );
  });

  it("clears the request body when switching between GET and POST", async () => {
    const user = userEvent.setup();

    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    const method = screen.getByLabelText(/http method/i);
    await user.selectOptions(method, "POST");
    setInputValue(screen.getByLabelText(/request body/i), '{"symbol":"{SYMBOL}"}');

    await user.selectOptions(method, "GET");
    expect(screen.queryByLabelText(/request body/i)).not.toBeInTheDocument();

    await user.selectOptions(method, "POST");
    expect(screen.getByLabelText(/request body/i)).toHaveValue("");
  });

  function fillLatestSource(url: string) {
    setInputValue(screen.getByLabelText(/url template/i), url);
    setInputValue(screen.getByPlaceholderText("$.data.price"), "$.price");
  }

  async function submittedPayload() {
    const createButton = screen.getByRole("button", { name: /create provider/i });
    fireEvent.submit(createButton.closest("form")!);
    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    return createProvider.mock.calls[0][0] as NewCustomProvider;
  }

  it("creates providers that serve only the securities assigned to them", async () => {
    render(<CustomProviderForm open onOpenChange={vi.fn()} />);
    fillLatestSource("https://funds.example.com/nav/{ISIN}");

    expect(screen.getByRole("radio", { name: /only securities assigned/i })).toBeChecked();
    expect(screen.queryByLabelText(/order among fallbacks/i)).not.toBeInTheDocument();
    expect((await submittedPayload()).useAsFallback).toBe(false);
  });

  it("lets keyboard users switch the usage with arrow keys", async () => {
    const user = userEvent.setup();
    render(<CustomProviderForm open onOpenChange={vi.fn()} />);

    screen.getByRole("radio", { name: /only securities assigned/i }).focus();
    await user.keyboard("{ArrowDown}");
    await waitFor(() =>
      expect(screen.getByRole("radio", { name: /also as a fallback/i })).toBeChecked(),
    );

    expect(screen.getByLabelText(/order among fallbacks/i)).toBeInTheDocument();
  });

  it("sends fallback use and its order when chosen", async () => {
    const user = userEvent.setup();
    render(<CustomProviderForm open onOpenChange={vi.fn()} />);
    fillLatestSource("https://funds.example.com/nav/{ISIN}");

    await user.click(screen.getByRole("radio", { name: /also as a fallback/i }));
    setInputValue(screen.getByLabelText(/order among fallbacks/i), "7");

    expect(screen.queryByText(/needs \{SYMBOL\} or \{ISIN\}/i)).not.toBeInTheDocument();
    const payload = await submittedPayload();
    expect(payload.useAsFallback).toBe(true);
    expect(payload.priority).toBe(7);
  });

  it("explains that fallback use needs an identity placeholder", async () => {
    const user = userEvent.setup();
    render(<CustomProviderForm open onOpenChange={vi.fn()} />);
    fillLatestSource("https://funds.example.com/nav?fund=abc");

    await user.click(screen.getByRole("radio", { name: /also as a fallback/i }));

    expect(screen.getByText(/needs \{SYMBOL\} or \{ISIN\}/i)).toBeInTheDocument();
  });

  it("lists the securities using the provider and warns about mapping-only ones", async () => {
    const user = userEvent.setup();
    const provider: CustomProviderWithSources = {
      id: "fund",
      name: "Fund",
      description: "",
      enabled: true,
      priority: 50,
      useAsFallback: false,
      sources: [
        {
          id: "fund:latest",
          providerId: "fund",
          kind: "latest",
          format: "json",
          url: "https://funds.example.com/nav/{ISIN}",
          pricePath: "$.price",
        },
      ],
    };
    const usage = {
      assigned: [{ id: "fund-a", displayCode: "FUNDA" } as Asset],
      mappedOnly: [{ id: "aapl", displayCode: "AAPL" } as Asset],
      leftover: [],
    };

    render(<CustomProviderForm open onOpenChange={vi.fn()} provider={provider} usage={usage} />);

    expect(screen.getByText("Assigned (1)")).toBeInTheDocument();
    expect(screen.getByText("FUNDA")).toBeInTheDocument();
    expect(screen.getByText("Symbol mapping only (1)")).toBeInTheDocument();
    expect(screen.getByText("AAPL")).toBeInTheDocument();
    expect(screen.getByText(/won't use this provider/i)).toBeInTheDocument();

    await user.click(screen.getByRole("radio", { name: /also as a fallback/i }));
    expect(screen.queryByText(/won't use this provider/i)).not.toBeInTheDocument();
  });
});
