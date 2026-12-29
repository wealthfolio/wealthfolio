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
  comment?: string | null;
  notes?: string;
  description?: string;
  amount?: string;
}

let current: Values | undefined;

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
  activityType?: ActivityType;
  notesName?: "comment" | "notes";
  withText?: boolean;
}

function SectionForm({
  defaults = {},
  activityType = ActivityType.CREDIT,
  notesName = "comment",
  withText = true,
}: SectionFormProps) {
  const form = useForm<Values>({ defaultValues: defaults });
  // The activity forms watch their amount, so typing in it updates the form state.
  form.watch("amount");
  return (
    <FormProvider {...form}>
      <input aria-label="Amount" {...form.register("amount")} />
      <AdvancedOptionsSection<Values>
        currencyName={withText ? undefined : "currency"}
        activityType={activityType}
      >
        {withText && (
          <>
            <DescriptionInput />
            <NotesInput name={notesName} />
          </>
        )}
      </AdvancedOptionsSection>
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

it("stays closed while another field of the form is edited", async () => {
  const user = userEvent.setup();
  render(<SectionForm defaults={{ comment: "Stored note" }} />);
  await user.click(trigger());
  expect(trigger()).toHaveAttribute("aria-expanded", "false");

  await user.type(screen.getByRole("textbox", { name: "Amount" }), "1");
  expect(trigger()).toHaveAttribute("aria-expanded", "false");
});

it("does not let another tab reopen a section closed by hand", async () => {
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
