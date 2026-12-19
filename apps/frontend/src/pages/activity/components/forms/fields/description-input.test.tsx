import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { FormProvider, useForm, type UseFormReturn } from "react-hook-form";
import { expect, it, vi } from "vitest";
import { DescriptionInput } from "./description-input";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

it("stays undefined until typed, and is blank once cleared", async () => {
  let form!: UseFormReturn<{ description?: string }>;
  function Harness() {
    form = useForm<{ description?: string }>();
    return (
      <FormProvider {...form}>
        <DescriptionInput />
      </FormProvider>
    );
  }
  render(<Harness />);
  const input = screen.getByLabelText("activity:detail.description");
  expect(input).toHaveAttribute("dir", "auto");
  expect(form.getValues("description")).toBeUndefined();

  await userEvent.type(input, "CARD TESCO");
  expect(form.getValues("description")).toBe("CARD TESCO");
  await userEvent.clear(input);
  expect(form.getValues("description")).toBe("");
});

it("keeps the line breaks of an imported description while it is edited", async () => {
  let form!: UseFormReturn<{ description?: string }>;
  function Harness() {
    form = useForm<{ description?: string }>({
      defaultValues: { description: "CARD TESCO\nREF 3021" },
    });
    return (
      <FormProvider {...form}>
        <DescriptionInput />
      </FormProvider>
    );
  }
  render(<Harness />);
  await userEvent.type(screen.getByLabelText("activity:detail.description"), "!");
  expect(form.getValues("description")).toBe("CARD TESCO\nREF 3021!");
});
