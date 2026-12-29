import { render, screen } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";

import { SavingGoals } from "./goals";

const queryMocks = vi.hoisted(() => ({
  goalType: "home",
  unavailable: false,
  progress: 0.285 as number | null,
  statusHealth: "at_risk",
  isBalanceHidden: false,
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "Asia/Shanghai", baseCurrency: "CAD" } }),
}));

vi.mock("@tanstack/react-query", () => ({
  useQuery: () => ({
    data: [
      {
        id: "goal-1",
        goalType: queryMocks.goalType,
        title: "Retirement",
        statusLifecycle: "active",
        statusHealth: queryMocks.statusHealth,
        priority: 1,
        // Saved while the base currency was USD; amounts are in the current base currency.
        currency: "USD",
        targetDate: "2034-08-09",
        summaryCurrentValue: queryMocks.unavailable ? null : 980_000,
        summaryTargetAmount: 3_433_731,
        summaryProgress: queryMocks.unavailable ? null : queryMocks.progress,
        createdAt: "2026-01-01T00:00:00Z",
        updatedAt: "2026-01-01T00:00:00Z",
      },
    ],
    isLoading: false,
  }),
}));

vi.mock("@/features/goals/hooks/use-goal-detail", () => ({
  useRetirementOverview: () => ({
    data: { analysisMode: "fire", desiredFireAge: 65, fiAge: 54, fiReached: false },
  }),
}));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: queryMocks.isBalanceHidden }),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (
      key: string,
      options?: { count?: number; years?: number; months?: number; amount?: string },
    ) => {
      if (key === "goals:card.months_left") return `${options?.count} MOIS RESTANTS`;
      if (key === "goals:card.years_left") return `${options?.count} ANS RESTANTS`;
      if (key === "goals:card.years_months_left") {
        return `${options?.years} A ${options?.months} M RESTANTS`;
      }
      if (key === "dashboard:goals.of_target") return `SUR ${options?.amount}`;
      return key;
    },
  }),
}));

describe("SavingGoals localization", () => {
  beforeAll(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-08-18T12:00:00Z"));
  });

  afterAll(() => {
    vi.useRealTimers();
  });

  it("marks a deadline due on the configured calendar day", () => {
    vi.setSystemTime(new Date("2034-08-08T16:30:00Z"));
    render(
      <MemoryRouter>
        <FormattingProvider locale="en-US">
          <SavingGoals />
        </FormattingProvider>
      </MemoryRouter>,
    );
    expect(screen.getByText("dashboard:goals.time_due")).toBeInTheDocument();
    vi.setSystemTime(new Date("2026-08-18T12:00:00Z"));
  });

  it("labels a retirement goal's projected age instead of counting down to it", () => {
    queryMocks.goalType = "retirement";
    try {
      render(
        <MemoryRouter>
          <SavingGoals />
        </MemoryRouter>,
      );
      expect(screen.getByText("goals:card.projected_fi_at_age")).toBeInTheDocument();
      expect(screen.queryByText(/RESTANTS/)).not.toBeInTheDocument();
    } finally {
      queryMocks.goalType = "home";
    }
  });

  it("shows unavailable savings instead of zero progress", () => {
    queryMocks.unavailable = true;
    try {
      render(
        <MemoryRouter>
          <SavingGoals />
        </MemoryRouter>,
      );
      expect(screen.getByText("–")).toBeInTheDocument();
      expect(screen.getByText("N/A")).toBeInTheDocument();
      expect(screen.queryByText(/^0%$/)).not.toBeInTheDocument();
    } finally {
      queryMocks.unavailable = false;
    }
  });

  it.each([
    { status: "on_track", ring: ".stroke-success", reached: true },
    // No deadline, so no status.
    { status: "not_applicable", ring: ".stroke-success", reached: true },
    { status: "at_risk", ring: ".stroke-warning", reached: false },
    { status: "off_track", ring: ".stroke-destructive", reached: false },
  ])("draws a full $status goal, with a check only when reached", ({ status, ring, reached }) => {
    queryMocks.progress = 1;
    queryMocks.statusHealth = status;
    try {
      const { container } = render(
        <MemoryRouter>
          <FormattingProvider locale="en-US">
            <SavingGoals />
          </FormattingProvider>
        </MemoryRouter>,
      );
      expect(container.querySelector(ring)).toBeInTheDocument();
      expect(container.querySelectorAll("svg.text-success")).toHaveLength(reached ? 1 : 0);
      // The check replaces the percentage on screen, not for screen readers.
      expect(screen.getByText("100%").classList.contains("sr-only")).toBe(reached);
    } finally {
      queryMocks.progress = 0.285;
      queryMocks.statusHealth = "at_risk";
    }
  });

  it("hides the saved and target amounts with the balances", () => {
    queryMocks.isBalanceHidden = true;
    try {
      render(
        <MemoryRouter>
          <SavingGoals />
        </MemoryRouter>,
      );
      expect(screen.getByText("••••")).toBeInTheDocument();
      expect(screen.getByText("SUR ••••")).toBeInTheDocument();
    } finally {
      queryMocks.isBalanceHidden = false;
    }
  });

  it("shows no percentage when the balance is known but the progress isn't", () => {
    queryMocks.progress = null;
    try {
      render(
        <MemoryRouter>
          <FormattingProvider locale="en-US">
            <SavingGoals />
          </FormattingProvider>
        </MemoryRouter>,
      );
      expect(screen.getByText("–")).toBeInTheDocument();
      expect(screen.queryByText("0%")).not.toBeInTheDocument();
    } finally {
      queryMocks.progress = 0.285;
    }
  });

  it("formats progress and remaining time with the active locales", () => {
    render(
      <MemoryRouter>
        <FormattingProvider locale="fr-FR" uiLocale="fr">
          <SavingGoals />
        </FormattingProvider>
      </MemoryRouter>,
    );

    expect(screen.getByText(/^29[\u00a0\u202f ]%$/)).toBeInTheDocument();
    expect(screen.getByText("7 A 11 M RESTANTS")).toBeInTheDocument();
  });

  it("formats amounts in the base currency, not the goal's saved currency", () => {
    render(
      <MemoryRouter>
        <FormattingProvider locale="en-CA">
          <SavingGoals />
        </FormattingProvider>
      </MemoryRouter>,
    );

    expect(screen.getByText("$980K")).toBeInTheDocument();
    expect(screen.getByText("SUR $3.43M")).toBeInTheDocument();
    expect(screen.queryByText(/US\$/)).not.toBeInTheDocument();
  });
});
