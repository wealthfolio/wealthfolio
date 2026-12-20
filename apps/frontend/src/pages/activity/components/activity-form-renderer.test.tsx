import { ACTIVITY_SUBTYPES, ActivityType } from "@/lib/constants";
import type { ActivityDetails } from "@/lib/types";
import { render, screen } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import { ACTIVITY_FORM_CONFIG, type PickerActivityType } from "../config/activity-form-config";
import { ActivityFormRenderer } from "./activity-form-renderer";
import type { AccountSelectOption } from "./forms/fields";

vi.mock("@/hooks/use-settings", () => ({
  useSettings: () => ({ data: { baseCurrency: "USD" } }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-holdings", () => ({
  useHoldings: () => ({
    holdings: [],
    isLoading: false,
    isFetching: false,
    isError: false,
    isUpdating: false,
    isComplete: true,
  }),
}));

const accounts: AccountSelectOption[] = [{ value: "cad", label: "CAD account", currency: "CAD" }];

beforeAll(() => {
  if (!HTMLElement.prototype.scrollIntoView) {
    HTMLElement.prototype.scrollIntoView = () => undefined;
  }
});

beforeEach(() => localStorage.clear());

function renderEdit(
  type: Exclude<PickerActivityType, "CONVERSION">,
  currency: string,
  assetQuoteCcy?: string,
) {
  const activityType = type === "TRANSFER" ? ActivityType.TRANSFER_OUT : type;
  const activity: Partial<ActivityDetails> = {
    id: "synthetic-activity",
    accountId: "cad",
    activityType,
    date: "2026-09-01T12:00:00Z",
    currency,
    assetId: "synthetic-asset",
    assetSymbol: "SYNTHETIC",
    assetQuoteCcy,
    instrumentType: "EQUITY",
    quantity: "1",
    unitPrice: "10",
    amount: "10",
    ...(type === "TRANSFER" && { metadata: { flow: { is_external: true } } }),
    ...(type === ActivityType.INTEREST && { subtype: ACTIVITY_SUBTYPES.STAKING_REWARD }),
  };
  const defaults = ACTIVITY_FORM_CONFIG[type].getDefaults(activity, accounts);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ActivityFormRenderer
        selectedType={type}
        formIdentity={activity.id}
        accounts={accounts}
        defaultValues={defaults}
        originalActivity={activity}
        isEditing
        onSubmit={vi.fn()}
      />
    </QueryClientProvider>,
  );
  return defaults;
}

const assetForms = [
  ActivityType.DIVIDEND,
  ActivityType.SPLIT,
  "TRANSFER",
  ActivityType.INTEREST,
  ActivityType.ADJUSTMENT,
] as const;

it.each(assetForms)("uses the stored asset quote before the account currency for %s", (type) => {
  renderEdit(type, "EUR", "EUR");
  expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "false");
});

it.each(assetForms)("opens %s when its currency differs from the stored asset quote", (type) => {
  renderEdit(type, "CAD", "EUR");
  expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "true");
});

it.each([ActivityType.BUY, ActivityType.SELL] as const)(
  "uses the stored asset quote for an edited %s when it is known",
  (type) => {
    renderEdit(type, "EUR", "EUR");
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "false");
  },
);

it.each([ActivityType.BUY, ActivityType.SELL] as const)(
  "uses the account default for an edited %s when the asset quote is unknown",
  (type) => {
    const defaults = renderEdit(type, "EUR");
    expect(defaults).toMatchObject({ symbolQuoteCcy: "EUR" });
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "true");
  },
);

it.each([ActivityType.BUY, ActivityType.SELL] as const)(
  "keeps an edited %s closed when its currency matches the account and the asset quote is unknown",
  (type) => {
    renderEdit(type, "CAD");
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "false");
  },
);
