import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { FormattingProvider } from "@wealthfolio/ui";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RiskFreeRateSettings } from "./risk-free-rate-settings";

const updateSettings = vi.fn();
let saved: string | undefined;

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "INR", riskFreeRatePercent: saved },
    updateSettings,
  }),
}));

const LABEL = "Yearly rate (%)";
const ERROR = "Enter a yearly rate above -100% and at most 1000%, with up to two decimals.";

async function chooseFixed() {
  await userEvent.click(screen.getByRole("radio", { name: /^Fixed yearly rate/ }));
  return screen.getByLabelText(LABEL);
}

describe("RiskFreeRateSettings", () => {
  beforeEach(() => {
    saved = undefined;
    // Saving updates the settings the card reads, as the app's mutation does.
    updateSettings
      .mockReset()
      .mockImplementation(async (update: { riskFreeRatePercent: string }) => {
        saved = update.riskFreeRatePercent || undefined;
      });
  });

  it("starts at none and saves a fixed yearly rate in percent", async () => {
    render(<RiskFreeRateSettings />);

    expect(screen.getByText(/what cash in INR earns/)).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(screen.queryByLabelText(LABEL)).toBeNull();

    await userEvent.type(await chooseFixed(), "6.5");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.5" });
  });

  it("shows the saved rate, and removes it with none", async () => {
    saved = "6.5";
    render(<RiskFreeRateSettings />);

    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    expect(screen.getByLabelText(LABEL)).toHaveValue("6.5");

    await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "" });
  });

  it("saves a negative rate, and a pasted one, as written without trailing zeros", async () => {
    render(<RiskFreeRateSettings />);

    await userEvent.type(await chooseFixed(), "-0.75");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "-0.75" });

    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.click(input);
    await userEvent.paste("6.5500");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "6.55" });
  });

  it("reads and saves the rate in the user's number format", async () => {
    saved = "-0.75";
    render(
      <FormattingProvider locale="de-DE">
        <RiskFreeRateSettings />
      </FormattingProvider>,
    );

    const input = screen.getByLabelText(LABEL);
    expect(input).toHaveValue("-0,75");
    await userEvent.clear(input);
    await userEvent.type(input, "6,55");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.55" });
  });

  it.each([
    ["ar-EG", "٦٫٥"],
    ["zh-Hans-CN-u-nu-hanidec", "六.五"],
  ])("reads a rate in %s digits", async (locale, typed) => {
    render(
      <FormattingProvider locale={locale}>
        <RiskFreeRateSettings />
      </FormattingProvider>,
    );

    await userEvent.type(await chooseFixed(), typed);
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.5" });
  });

  function renderIn(locale: string) {
    return (
      <FormattingProvider locale={locale}>
        <RiskFreeRateSettings />
      </FormattingProvider>
    );
  }

  // A rate being typed when the number format changes is rewritten in the new
  // one: it keeps its value, and is read in the format it shows.
  it.each([
    ["6.5", "7.25", "7,25", "7.25"],
    ["6", "1,000", "1000", "1000"],
  ])(
    "keeps a rate typed over %s as %s through a change of number format",
    async (savedRate, typed, shown, sent) => {
      saved = savedRate;
      const { rerender } = render(renderIn("en-US"));
      const input = screen.getByLabelText(LABEL);
      await userEvent.clear(input);
      await userEvent.type(input, typed);

      rerender(renderIn("de-DE"));
      await waitFor(() => expect(screen.getByLabelText(LABEL)).toHaveValue(shown));
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

      expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: sent });
    },
  );

  it("reads a rate typed after a change of number format in the new one", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("en-US"));
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.25");
    rerender(renderIn("de-DE"));
    await waitFor(() => expect(input).toHaveValue("7,25"));

    await userEvent.clear(input);
    await userEvent.type(input, "1,000");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "1" });
  });

  it("keeps a decimal mark typed last through a change of number format", async () => {
    const { rerender } = render(renderIn("en-US"));
    const input = await chooseFixed();
    await userEvent.type(input, "7.");
    rerender(renderIn("de-DE"));
    await waitFor(() => expect(input).toHaveValue("7,"));

    await userEvent.type(input, "5");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.5" });
  });

  it("refuses text the old number format couldn't read until it is typed again", async () => {
    const { rerender } = render(renderIn("en-US"));
    const input = await chooseFixed();
    // Not a number in US format; in German it would read 7.25.
    await userEvent.type(input, "7,25");
    rerender(renderIn("de-DE"));
    expect(input).toHaveValue("7,25");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(await screen.findByText(ERROR)).toBeInTheDocument();
    expect(updateSettings).not.toHaveBeenCalled();

    await userEvent.clear(input);
    await userEvent.type(input, "7,25");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
  });

  it("saves once while a save is on its way, and then shows it in the format shown", async () => {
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
    const { rerender } = render(renderIn("de-DE"));
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7,2500");
    const button = screen.getByRole("button", { name: "Save rate" });

    await userEvent.click(button);
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
    rerender(renderIn("en-US"));
    await waitFor(() => expect(input).toHaveValue("7.2500"));
    // Locked while it saves: nothing typed now could be lost to the save.
    expect(button).toBeDisabled();
    expect(input).toHaveAttribute("readonly");
    await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    await userEvent.click(button);
    expect(updateSettings).toHaveBeenCalledTimes(1);
    await act(async () => finish());

    expect(input).toHaveValue("7.25");
    expect(input).not.toHaveAttribute("readonly");
    expect(button).toBeEnabled();
    updateSettings.mockResolvedValue(undefined);
    await userEvent.click(button);
    expect(updateSettings).toHaveBeenCalledTimes(2);
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "7.25" });
  });

  it.each(["$6.5", "6.5 USD"])(
    "keeps %s, an amount of money, as typed and refused through a change of number format",
    async (money) => {
      const { rerender } = render(renderIn("en-US"));
      const input = await chooseFixed();
      await userEvent.type(input, money);
      rerender(renderIn("de-DE"));
      expect(input).toHaveValue(money);
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
      expect(await screen.findByText(ERROR)).toBeInTheDocument();

      // An edit that keeps the currency is still refused.
      await userEvent.type(input, " ");
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
      expect(updateSettings).not.toHaveBeenCalled();

      await userEvent.clear(input);
      await userEvent.type(input, "6,5");
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
      expect(updateSettings).toHaveBeenCalledTimes(1);
      expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "6.5" });
    },
  );

  it("keeps the field focused and the rate as typed while Enter saves it", async () => {
    saved = "6.5";
    let fail = () => {};
    updateSettings.mockImplementation(
      () => new Promise<void>((_resolve, reject) => (fail = () => reject(new Error("offline")))),
    );
    render(renderIn("en-US"));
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

  it("lets Escape drop a rate being typed, and then follows the saved one", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("en-US"));
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.25{Escape}");
    expect(input).toHaveValue("6.5");

    saved = undefined;
    rerender(renderIn("en-US"));
    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(screen.queryByLabelText(LABEL)).toBeNull();
  });

  it("shows the rate as saved, and then follows one saved elsewhere", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("en-US"));
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.2500");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
    await waitFor(() => expect(input).toHaveValue("7.25"));

    saved = "8.5";
    rerender(renderIn("en-US"));
    expect(input).toHaveValue("8.5");

    // Saved as none, then a rate set elsewhere: the card shows it.
    await userEvent.click(screen.getByRole("radio", { name: /^None/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenLastCalledWith({ riskFreeRatePercent: "" });
    await waitFor(() => expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked());
    saved = "9";
    rerender(renderIn("en-US"));
    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    expect(screen.getByLabelText(LABEL)).toHaveValue("9");
  });

  it("follows a rate saved elsewhere, but keeps one being typed", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("de-DE"));
    saved = "8.5";
    rerender(renderIn("de-DE"));
    const input = screen.getByLabelText(LABEL);
    await waitFor(() => expect(input).toHaveValue("8,5"));

    await userEvent.clear(input);
    await userEvent.type(input, "7,25");
    saved = "9";
    rerender(renderIn("de-DE"));
    expect(input).toHaveValue("7,25");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
  });

  it("keeps a rate being typed shown when the rate is removed elsewhere", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("en-US"));
    const input = screen.getByLabelText(LABEL);
    await userEvent.clear(input);
    await userEvent.type(input, "7.25");
    saved = undefined;
    rerender(renderIn("de-DE"));

    expect(screen.getByRole("radio", { name: /^Fixed yearly rate/ })).toBeChecked();
    await waitFor(() => expect(screen.getByLabelText(LABEL)).toHaveValue("7,25"));
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));
    expect(updateSettings).toHaveBeenCalledWith({ riskFreeRatePercent: "7.25" });
  });

  it("shows none when the rate is removed elsewhere and none is being typed", async () => {
    saved = "6.5";
    const { rerender } = render(renderIn("en-US"));
    saved = undefined;
    rerender(renderIn("en-US"));

    expect(screen.getByRole("radio", { name: /^None/ })).toBeChecked();
    expect(screen.queryByLabelText(LABEL)).toBeNull();
  });

  it.each([
    ["en-US", "$6.5"],
    ["en-US", "6.5 USD"],
    ["de-DE", "6,5 €"],
  ])("refuses an amount of money in %s, %s, as a rate", async (locale, typed) => {
    render(
      <FormattingProvider locale={locale}>
        <RiskFreeRateSettings />
      </FormattingProvider>,
    );

    await userEvent.type(await chooseFixed(), typed);
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(await screen.findByText(ERROR)).toBeInTheDocument();
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it.each(["", "-100", "1000.01", "6.555", "6.550000001", "6.5e0"])(
    "refuses %j typed as a fixed rate",
    async (typed) => {
      render(<RiskFreeRateSettings />);

      const input = await chooseFixed();
      if (typed) await userEvent.type(input, typed);
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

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
      render(<RiskFreeRateSettings />);

      const input = await chooseFixed();
      await userEvent.click(input);
      await userEvent.paste(pasted);
      expect(input).toHaveValue(pasted);
      await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

      expect(await screen.findByText(ERROR)).toBeInTheDocument();
      expect(updateSettings).not.toHaveBeenCalled();
    },
  );

  // A number input showed both at eight places as the same "-100.00000000",
  // and sent "-100", which the server refuses.
  it("refuses a rate pasted over one it can't tell apart from", async () => {
    render(<RiskFreeRateSettings />);

    const input = await chooseFixed();
    await userEvent.type(input, "-100.00000000");
    await userEvent.tripleClick(input);
    await userEvent.paste("-99.9999999999");
    expect(input).toHaveValue("-99.9999999999");
    await userEvent.click(screen.getByRole("button", { name: "Save rate" }));

    expect(await screen.findByText(ERROR)).toBeInTheDocument();
    expect(updateSettings).not.toHaveBeenCalled();
  });
});
