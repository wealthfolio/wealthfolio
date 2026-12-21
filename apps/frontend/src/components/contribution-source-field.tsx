import type { ContributionLimit } from "@/lib/types";
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@wealthfolio/ui";
import { useFormContext } from "react-hook-form";
import { useTranslation } from "react-i18next";

export function ContributionSourceField({ forLimit = false }: { forLimit?: boolean }) {
  const { control } = useFormContext<Pick<ContributionLimit, "contributionType">>();
  const { t } = useTranslation();
  const items = [
    {
      value: "none",
      label: forLimit
        ? t("common:contribution_source.all")
        : t("common:contribution_source.unclassified"),
    },
    {
      value: "employee",
      label: forLimit
        ? t("common:contribution_source.limit_employee")
        : t("common:contribution_source.employee"),
    },
    {
      value: "employer",
      label: forLimit
        ? t("common:contribution_source.limit_employer")
        : t("common:contribution_source.employer"),
    },
  ];

  return (
    <FormField
      control={control}
      name="contributionType"
      render={({ field }) => (
        <FormItem>
          <FormLabel>{t("common:contribution_source.label")}</FormLabel>
          <Select
            items={items}
            value={field.value ?? "none"}
            onValueChange={(value) => field.onChange(value === "none" ? null : value)}
          >
            <FormControl>
              <SelectTrigger ref={field.ref} onBlur={field.onBlur}>
                <SelectValue />
              </SelectTrigger>
            </FormControl>
            <SelectContent>
              {items.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {forLimit && (
            <FormDescription className="text-xs">
              {t("common:contribution_source.limit_help")}
            </FormDescription>
          )}
          <FormMessage />
        </FormItem>
      )}
    />
  );
}
