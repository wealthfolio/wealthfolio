import { render, screen } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import i18n from "i18next";
import { cloneElement, type ReactElement } from "react";
import { afterEach, expect, it, vi } from "vitest";
import frenchGoals from "@/i18n/locales/fr/goals.json";
import { RetirementChart } from "./retirement-portfolio-chart";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
// jsdom has no layout, so give the chart a size.
vi.mock("recharts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("recharts")>()),
  ResponsiveContainer: ({ children }: { children: ReactElement<object> }) =>
    cloneElement(children, { width: 600, height: 320 } as object),
}));

afterEach(async () => {
  await i18n.changeLanguage("en");
});

it.each(["en", "fr"])(
  "marks the retirement age on the axis and the chart in %s",
  async (language) => {
    i18n.addResourceBundle("fr", "goals", frenchGoals);
    await i18n.changeLanguage(language);
    const data = [60, 61, 62, 63, 64, 65, 66, 67, 68].map((age) => ({
      age,
      portfolio: 1_000_000,
      portfolioStart: 1_000_000,
      portfolioEnd: 1_000_000,
      target: 900_000,
      withdrawal: 0,
      phase: age < 65 ? "accumulation" : "fire",
      annualContribution: 0,
      annualIncome: 0,
      annualExpenses: 0,
      netChange: 0,
    }));
    const { container } = render(
      <FormattingProvider locale="en-US">
        <RetirementChart
          data={data}
          currency="USD"
          retirementAge={65}
          valueMode="real"
          plannerMode="traditional"
          projectedIsOnTrack
        />
      </FormattingProvider>,
    );

    expect(screen.getByText(language === "fr" ? "Âge 65" : "Age 65")).toBeInTheDocument();
    expect(screen.getByText("60")).toBeInTheDocument();
    // The vertical line and the two callouts, each drawn as two segments.
    expect(container.querySelectorAll(".recharts-reference-line-line")).toHaveLength(5);
  },
);
