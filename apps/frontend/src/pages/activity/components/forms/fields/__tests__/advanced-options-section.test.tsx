import { ACTIVITY_SUBTYPES, ActivityType } from "@/lib/constants";
import { act, render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { SheetNavigation } from "@wealthfolio/ui";
import { FormProvider, useForm } from "react-hook-form";
import { beforeEach, expect, it, vi } from "vitest";

import { AdvancedOptionsSection } from "../advanced-options-section";
import { DescriptionInput } from "../description-input";
import { NotesInput } from "../notes-input";

const profile = vi.hoisted(() => ({ id: "profile-a" }));
vi.mock("@/features/profiles/session", () => ({
  selectedProfileId: () => profile.id,
  usesLegacyPreferences: () => false,
}));

const preferenceKey = "activity-advanced-options-open";

if (typeof ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
}
if (!HTMLElement.prototype.scrollIntoView) {
  HTMLElement.prototype.scrollIntoView = () => undefined;
}

interface Values {
  subtype?: string | null;
  currency?: string;
  fxRate?: number | null;
  comment?: string | null;
  notes?: string;
  description?: string;
}

let current: Values | undefined;
let resetForm: (values: Values) => void;

function PhoneForm() {
  const form = useForm<Values>({ defaultValues: { subtype: null } });
  current = form.watch();
  return (
    <SheetNavigation>
      <FormProvider {...form}>
        <AdvancedOptionsSection<Values>
          subtypeName="subtype"
          activityType={ActivityType.DIVIDEND}
          showCurrency={false}
          showFxRate={false}
          variant="mobile"
          defaultOpen
        />
      </FormProvider>
    </SheetNavigation>
  );
}

interface SectionFormProps {
  defaults?: Values;
  isEditing?: boolean;
  activityType?: ActivityType;
  assetCurrency?: string;
  disclosureAssetCurrency?: string | null;
  accountCurrency?: string;
  disclosureAccountCurrency?: string | null;
  baseCurrency?: string;
  notesName?: "comment" | "notes";
  withText?: boolean;
  showSection?: boolean;
}

function SectionForm({
  defaults = {},
  isEditing,
  activityType = ActivityType.CREDIT,
  assetCurrency,
  disclosureAssetCurrency,
  accountCurrency,
  disclosureAccountCurrency,
  baseCurrency,
  notesName = "comment",
  withText = true,
  showSection = true,
}: SectionFormProps) {
  const form = useForm<Values>({ defaultValues: defaults });
  resetForm = form.reset;
  return (
    <FormProvider {...form}>
      {showSection && (
        <AdvancedOptionsSection<Values>
          isEditing={isEditing}
          currencyName="currency"
          fxRateName="fxRate"
          subtypeName="subtype"
          activityType={activityType}
          assetCurrency={assetCurrency}
          disclosureAssetCurrency={disclosureAssetCurrency}
          accountCurrency={accountCurrency}
          disclosureAccountCurrency={disclosureAccountCurrency}
          baseCurrency={baseCurrency}
        >
          {withText && (
            <>
              <DescriptionInput />
              <NotesInput name={notesName} />
            </>
          )}
        </AdvancedOptionsSection>
      )}
    </FormProvider>
  );
}

const trigger = () => screen.getByTestId("advanced-options-button");

beforeEach(() => {
  localStorage.clear();
  profile.id = "profile-a";
});

it("opens the subtype list as a screen of a phone form's sheet", async () => {
  const user = userEvent.setup();
  render(<PhoneForm />);
  const trigger = screen.getByTestId("subtype-select");
  expect(trigger).toHaveTextContent("None");

  await user.click(trigger);

  // The Select opens its screen from its own open handler, a beat after the click.
  expect(await screen.findByRole("dialog", { name: "Subtype" })).toBeInTheDocument();
  await user.click(screen.getByRole("option", { name: /DRIP/ }));
  expect(current?.subtype).toBe(ACTIVITY_SUBTYPES.DRIP);
  expect(screen.queryByRole("dialog", { name: "Subtype" })).not.toBeInTheDocument();
  expect(screen.getByTestId("subtype-select")).toHaveTextContent("DRIP");
});

it("starts closed for an empty activity and remembers open and closed across activity types", async () => {
  const user = userEvent.setup();
  const first = render(<SectionForm />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  expect(localStorage.getItem(`profile:profile-a:${preferenceKey}`)).toBe("true");
  first.unmount();

  const second = render(<SectionForm activityType={ActivityType.ADJUSTMENT} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  expect(localStorage.getItem(`profile:profile-a:${preferenceKey}`)).toBe("false");
  second.unmount();

  render(<SectionForm />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it.each([
  ["notes", { comment: "Stored note" }, "comment"],
  ["description", { description: "Stored description" }, "comment"],
  ["notes field", { notes: "Stored note" }, "notes"],
] as const)("opens for an existing %s even when last closed", (_label, defaults, notesName) => {
  localStorage.setItem(`profile:profile-a:${preferenceKey}`, "false");
  render(<SectionForm defaults={defaults} notesName={notesName} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  expect(localStorage.getItem(`profile:profile-a:${preferenceKey}`)).toBe("false");
});

it("does not open for text fields rendered outside the disclosure", () => {
  render(
    <SectionForm
      defaults={{
        description: "Stored description",
        comment: "Stored comment",
        notes: "Stored note",
      }}
      withText={false}
    />,
  );
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("does not open for a subtype whose field is not shown", () => {
  render(<SectionForm activityType={ActivityType.FEE} defaults={{ subtype: "STORED_SUBTYPE" }} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("does not treat a seeded currency as an override on a new form", () => {
  render(<SectionForm isEditing={false} defaults={{ currency: "USD" }} accountCurrency="CAD" />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("waits for a known default before calling a currency non-default", () => {
  render(<SectionForm defaults={{ currency: "EUR" }} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it.each([
  ["a subtype", { subtype: ACTIVITY_SUBTYPES.REFUND }, true],
  ["an explicit FX rate, including 1", { fxRate: 1 }, true],
  ["a currency distinct from the account", { currency: "EUR" }, true],
  ["the account currency", { currency: "USD" }, false],
  ["empty subtype and FX", { subtype: " ", fxRate: null }, false],
  ["an unset FX rate", { fxRate: undefined }, false],
  ["a zero FX rate", { fxRate: 0 }, false],
] as const)("detects %s", (_label, defaults, open) => {
  render(<SectionForm defaults={defaults} accountCurrency="USD" />);
  expect(trigger()).toHaveAttribute("aria-expanded", String(open));
});

it("uses asset, then account, then base currency as the default", () => {
  const first = render(
    <SectionForm defaults={{ currency: "EUR" }} assetCurrency="EUR" accountCurrency="USD" />,
  );
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  first.unmount();

  const second = render(<SectionForm defaults={{ currency: "USD" }} baseCurrency="USD" />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  second.unmount();

  render(<SectionForm defaults={{ currency: "GBP" }} baseCurrency="USD" />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
});

it("uses the stored asset quote for disclosure instead of the live asset currency", () => {
  const first = render(
    <SectionForm
      defaults={{ currency: "EUR" }}
      assetCurrency="GBP"
      disclosureAssetCurrency="EUR"
      accountCurrency="CAD"
    />,
  );
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  first.unmount();

  render(
    <SectionForm
      defaults={{ currency: "EUR" }}
      assetCurrency="EUR"
      disclosureAssetCurrency={null}
      accountCurrency="CAD"
    />,
  );
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
});

it("uses the disclosure account currency without changing the displayed account currency", async () => {
  const user = userEvent.setup();
  render(
    <SectionForm
      defaults={{ currency: "CAD" }}
      accountCurrency="USD"
      disclosureAccountCurrency="CAD"
      baseCurrency="GBP"
    />,
  );
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  await user.click(trigger());
  expect(screen.getByRole("button", { name: "USD" })).toBeVisible();
  expect(screen.getByRole("button", { name: "GBP" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "CAD" })).not.toBeInTheDocument();
});

it("allows dismissing content for this form without suppressing it on the next edit", async () => {
  const user = userEvent.setup();
  const first = render(<SectionForm defaults={{ comment: "Stored note" }} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  first.unmount();

  const second = render(<SectionForm defaults={{ comment: "Another note" }} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  second.unmount();

  render(<SectionForm />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("reopens content when the same mounted form resets to another activity", async () => {
  const user = userEvent.setup();
  render(<SectionForm defaults={{ comment: "Stored note" }} />);
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");

  act(() => resetForm({ comment: "Another note" }));
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
});

it("keeps a manual close when the disclosure remounts under the same form baseline", async () => {
  const user = userEvent.setup();
  const defaults = { comment: "Stored note" };
  const { rerender } = render(<SectionForm defaults={defaults} />);
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");

  rerender(<SectionForm defaults={defaults} showSection={false} />);
  rerender(<SectionForm defaults={defaults} />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("does not let another tab reopen a manually dismissed baseline", async () => {
  const user = userEvent.setup();
  render(<SectionForm defaults={{ comment: "Stored note" }} />);
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");

  act(() => {
    const key = `profile:profile-a:${preferenceKey}`;
    localStorage.setItem(key, "true");
    window.dispatchEvent(new StorageEvent("storage", { key, newValue: "true" }));
  });
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("keeps the choice scoped to the selected profile", async () => {
  const user = userEvent.setup();
  const first = render(<SectionForm />);
  await user.click(trigger());
  first.unmount();

  profile.id = "profile-b";
  const second = render(<SectionForm />);
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
  expect(localStorage.getItem(`profile:profile-b:${preferenceKey}`)).toBeNull();
  await user.click(trigger());
  expect(localStorage.getItem(`profile:profile-b:${preferenceKey}`)).toBe("true");
  second.unmount();

  profile.id = "profile-a";
  render(<SectionForm />);
  expect(trigger()).toHaveAttribute("aria-expanded", "true");
  expect(localStorage.getItem(preferenceKey)).toBeNull();
});
