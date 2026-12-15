import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DirectionProvider, FormattingProvider } from "@wealthfolio/ui";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RiskFreeRateRow } from "./risk-free-rate-row";

const updateSettings = vi.fn();
let saved: string | undefined;
let savedAsset: string | undefined;
let settingsSaving = false;

vi.mock("@/hooks/use-settings-mutation", () => ({
  useIsSavingSettings: () => settingsSaving,
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "INR", riskFreeRatePercent: saved, riskFreeAssetId: savedAsset },
    updateSettings,
  }),
}));

vi.mock("@/pages/asset/hooks/use-assets", () => ({
  useAssets: () => ({
    assets: [
      { id: "proxy", kind: "INVESTMENT", quoteCcy: "INR", name: "Cash Fund" },
      { id: "foreign", kind: "INVESTMENT", quoteCcy: "USD", name: "Foreign Fund" },
      { id: "property", kind: "PROPERTY", quoteCcy: "INR", name: "Property" },
    ],
    isLoading: false,
    isError: false,
  }),
}));

const LABEL = "Yearly rate (%)";
const ERROR = "Enter a yearly rate above -100% and at most 1000%, with up to two decimals.";

function renderRow(locale?: string) {
  return render(
    locale ? (
      <FormattingProvider locale={locale}>
        <RiskFreeRateRow />
      </FormattingProvider>
    ) : (
      <RiskFreeRateRow />
    ),
  );
}

const row = () => screen.getByRole("group", { name: "Risk-free rate" });

async function edit() {
  await userEvent.click(screen.getByRole("button", { name: "Edit" }));
}

async function chooseFixed() {
  await edit();
  await userEvent.click(screen.getByRole("radio", { name: /^Fixed yearly rate/ }));
  return screen.getByLabelText(LABEL);
}

const save = () => userEvent.click(screen.getByRole("button", { name: "Save" }));

describe("RiskFreeRateRow", () => {
  beforeEach(() => {
    saved = undefined;
    savedAsset = undefined;
    settingsSaving = false;
    // Saving updates the settings the row reads, as the app's mutation does.
    updateSettings
      .mockReset()
      .mockImplementation(
        async (update: { riskFreeRatePercent?: string; riskFreeAssetId?: string }) => {
          saved = update.riskFreeRatePercent || undefined;
          savedAsset = update.riskFreeAssetId || undefined;
        },
      );
  });

  it.each(["ltr", "rtl"] as const)(
    "saves and clears an eligible security in %s",
    async (direction) => {
      render(
        <DirectionProvider direction={direction}>
          <div dir={direction}>
            <RiskFreeRateRow />
          </div>
        </DirectionProvider>,
      );
      await edit();
      await userEvent.click(screen.getByRole("radio", { name: /^Security/ }));
      const picker = screen.getByRole("combobox", { name: "Choose a security" });
      expect(screen.queryByRole("option", { name: "Foreign Fund" })).toBeNull();
      expect(screen.queryByRole("option", { name: "Property" })).toBeNull();
      expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
      await userEvent.selectOptions(picker, "proxy");
      await save();
      expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeAssetId: "proxy" });
      await waitFor(() => expect(row()).toHaveTextContent("Cash Fund"));

      await edit();
      expect(screen.getByRole("combobox", { name: "Choose a security" })).toHaveValue("proxy");
      await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
      await save();
      expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "" });
      await waitFor(() => expect(row()).toHaveTextContent("0% yearly"));
    },
  );

  it("shows the rate saved, to the decimals it was saved with, for the base currency", () => {
    const { rerender } = renderRow();
    expect(row()).toHaveTextContent("0% yearly · INR");

    saved = "6.5";
    rerender(<RiskFreeRateRow />);
    expect(row()).toHaveTextContent("6.5% yearly · INR");

    saved = "-0.75";
    rerender(<RiskFreeRateRow />);
    expect(row()).toHaveTextContent("-0.75% yearly · INR");
  });

  it("opens on none, saves a fixed yearly rate in percent, and shows it", async () => {
    renderRow();

    await edit();
    expect(screen.getByText(/what cash in INR earns/)).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /^None/ })).toHaveFocus();
    expect(screen.queryByLabelText(LABEL)).toBeNull();

    await userEvent.click(screen.getByRole("radio", { name: /^Fixed yearly rate/ }));
    await userEvent.type(screen.getByLabelText(LABEL), "6.5");
    await save();

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.5" });
    await waitFor(() => expect(screen.queryByLabelText(LABEL)).toBeNull());
    expect(row()).toHaveTextContent("6.5% yearly · INR");
    expect(screen.getByRole("button", { name: "Edit" })).toHaveFocus();
  });

  it("opens on the saved rate, and removes it with none", async () => {
    saved = "6.5";
    renderRow();

    await edit();
    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    expect(screen.getByLabelText(LABEL)).toHaveValue("6.5");
    expect(screen.getByLabelText(LABEL)).toHaveFocus();

    await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
    await save();

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "" });
    await waitFor(() => expect(row()).toHaveTextContent("0% yearly · INR"));
  });

  // Strict Mode, as the app runs in development, detaches and attaches the
  // field once more: that is no removal.
  it("keeps focus in the field in Strict Mode", async () => {
    saved = "6.5";
    render(
      <StrictMode>
        <RiskFreeRateRow />
      </StrictMode>,
    );

    await edit();

    expect(screen.getByLabelText(LABEL)).toHaveFocus();
  });

  it("closes without saving when the rate is unchanged", async () => {
    saved = "6.5";
    renderRow();

    await edit();
    await userEvent.type(screen.getByLabelText(LABEL), "0");
    await save();

    expect(updateSettings).not.toHaveBeenCalled();
    expect(screen.queryByLabelText(LABEL)).toBeNull();
  });

  it("leaves the rate as it was on Cancel, and on Escape without closing the sheet", async () => {
    saved = "6.5";
    const outside = vi.fn();
    render(
      <div onKeyDown={(event) => outside(event.key)}>
        <RiskFreeRateRow />
      </div>,
    );

    await edit();
    await userEvent.clear(screen.getByLabelText(LABEL));
    await userEvent.type(screen.getByLabelText(LABEL), "7.25");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByLabelText(LABEL)).toBeNull();
    expect(screen.getByRole("button", { name: "Edit" })).toHaveFocus();

    await edit();
    expect(screen.getByLabelText(LABEL)).toHaveValue("6.5");
    await userEvent.type(screen.getByLabelText(LABEL), "9{Escape}");
    expect(screen.queryByLabelText(LABEL)).toBeNull();
    expect(outside).not.toHaveBeenCalledWith("Escape");
    expect(updateSettings).not.toHaveBeenCalled();
    expect(row()).toHaveTextContent("6.5% yearly · INR");
  });

  it("leaves an input method's Escape to it, and to nothing around it", async () => {
    saved = "6.5";
    const outside = vi.fn();
    render(
      <div onKeyDown={(event) => outside(event.key)}>
        <RiskFreeRateRow />
      </div>,
    );
    await edit();
    const input = screen.getByLabelText(LABEL);

    fireEvent.keyDown(input, { key: "Escape", isComposing: true });
    fireEvent.keyDown(input, { key: "Escape", keyCode: 229 });

    expect(screen.getByLabelText(LABEL)).toBeInTheDocument();
    expect(outside).not.toHaveBeenCalledWith("Escape");
  });

  it("waits for a save still on its way from an editor closed with its sheet", async () => {
    saved = "6.5";
    settingsSaving = true;
    const { rerender } = renderRow();
    await edit();
    const input = screen.getByLabelText(LABEL);

    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    expect(input).toHaveAttribute("readonly");
    await userEvent.type(input, "{Enter}");
    expect(updateSettings).not.toHaveBeenCalled();

    // That save chose none: the choice follows it until one is made here, and
    // focus moves from the field it removed to the choice.
    expect(input).toHaveFocus();
    saved = undefined;
    settingsSaving = false;
    rerender(<RiskFreeRateRow />);
    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /^None/ })).toHaveFocus();
    await userEvent.click(screen.getByRole("radio", { name: /^Fixed yearly rate/ }));
    await userEvent.type(screen.getByLabelText(LABEL), "4");
    await save();
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "4" });
  });

  it("leaves focus that moved out of the editor where it is when that save lands", async () => {
    saved = "6.5";
    settingsSaving = true;
    const elsewhere = () => screen.getByRole("button", { name: "Close risk details" });
    const { rerender } = render(
      <>
        <button type="button">Close risk details</button>
        <RiskFreeRateRow />
      </>,
    );
    await edit();
    elsewhere().focus();

    saved = undefined;
    settingsSaving = false;
    rerender(
      <>
        <button type="button">Close risk details</button>
        <RiskFreeRateRow />
      </>,
    );

    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(elsewhere()).toHaveFocus();
  });

  it("saves a negative rate, and a pasted one, as written without trailing zeros", async () => {
    renderRow();

    await userEvent.type(await chooseFixed(), "-0.75");
    await save();
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "-0.75" });

    await edit();
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.paste("6.5500");
    await save();
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "6.55" });
  });

  it("reads and saves the rate in the user's number format", async () => {
    saved = "-0.75";
    renderRow("de-DE");
    expect(row()).toHaveTextContent("-0,75 %");

    await edit();
    const input = screen.getByLabelText(LABEL);
    expect(input).toHaveValue("-0,75");
    await userEvent.clear(input);
    await userEvent.type(input, "6,55");
    await save();

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.55" });
  });

  it.each([
    ["ar-EG", "٦٫٥"],
    ["zh-Hans-CN-u-nu-hanidec", "六.五"],
  ])("reads a rate in %s digits", async (locale, typed) => {
    renderRow(locale);

    await userEvent.type(await chooseFixed(), typed);
    await save();

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.5" });
  });

  it("saves once while a save is on its way, then closes", async () => {
    saved = "6.5";
    let finish = () => {};
    updateSettings.mockImplementation(
      (update: { riskFreeRatePercent: string }) =>
        new Promise<void>(
          (resolve) =>
            (finish = () => {
              saved = update.riskFreeRatePercent;
              resolve();
            }),
        ),
    );
    renderRow();
    await edit();
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.2500");
    const button = screen.getByRole("button", { name: "Save" });

    await userEvent.click(button);
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
    // Locked while it saves: nothing typed now could be lost to the save.
    expect(button).toBeDisabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(input).toHaveAttribute("readonly");
    await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    await userEvent.click(button);
    expect(updateSettings).toHaveBeenCalledTimes(1);
    await act(async () => finish());

    expect(screen.queryByLabelText(LABEL)).toBeNull();
    expect(row()).toHaveTextContent("7.25% yearly · INR");
  });

  it("keeps the field focused while Enter saves, and the rate as typed if it fails", async () => {
    saved = "6.5";
    let fail = () => {};
    updateSettings.mockImplementation(
      () => new Promise<void>((_resolve, reject) => (fail = () => reject(new Error("offline")))),
    );
    renderRow();
    await edit();
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.25{Enter}");
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });

    // Read-only rather than disabled: browsers move focus off a disabled field.
    expect(input).toHaveFocus();
    expect(input).toBeEnabled();
    expect(input).toHaveAttribute("readonly");
    await userEvent.type(input, "9{Escape}");
    expect(input).toHaveValue("7.25");
    await act(async () => fail());

    expect(input).toHaveFocus();
    expect(input).toHaveValue("7.25");
    await userEvent.type(input, "5");
    expect(input).toHaveValue("7.255");
  });

  it.each([
    ["en-US", "$6.5"],
    ["en-US", "6.5 USD"],
    ["de-DE", "6,5 €"],
  ])("refuses an amount of money in %s, %s, as a rate", async (locale, typed) => {
    renderRow(locale);

    await userEvent.type(await chooseFixed(), typed);
    await save();

    expect(await screen.findByText(ERROR)).toBeInTheDocument();
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it.each(["", "-100", "1000.01", "6.555", "6.550000001", "6.5e0"])(
    "refuses %j typed as a fixed rate",
    async (typed) => {
      renderRow();

      const input = await chooseFixed();
      if (typed) await userEvent.type(input, typed);
      await save();

      expect(await screen.findByText(ERROR)).toBeInTheDocument();
      expect(screen.getByLabelText(LABEL)).toHaveFocus();
      expect(updateSettings).not.toHaveBeenCalled();
    },
  );

  // Pasted, a number input rounded these to 1000, 6.55 and 0, which the
  // server then saved: the field keeps them as pasted and refuses them.
  it.each(["1000.00000000000001", "6.5500000001", "0.0000000001"])(
    "refuses %s pasted as a fixed rate, as pasted",
    async (pasted) => {
      renderRow();

      const input = await chooseFixed();
      await userEvent.click(input);
      await userEvent.paste(pasted);
      expect(input).toHaveValue(pasted);
      await save();

      expect(await screen.findByText(ERROR)).toBeInTheDocument();
      expect(updateSettings).not.toHaveBeenCalled();
    },
  );

  // A number input showed both at eight places as the same "-100.00000000",
  // and sent "-100", which the server refuses.
  it("refuses a rate pasted over one it can't tell apart from", async () => {
    renderRow();

    const input = await chooseFixed();
    await userEvent.type(input, "-100.00000000");
    await userEvent.tripleClick(input);
    await userEvent.paste("-99.9999999999");
    expect(input).toHaveValue("-99.9999999999");
    await save();

    expect(await screen.findByText(ERROR)).toBeInTheDocument();
    expect(updateSettings).not.toHaveBeenCalled();
  });
});
