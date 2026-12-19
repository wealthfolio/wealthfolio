import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  Textarea,
} from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import { useFormContext } from "react-hook-form";

interface DescribedForm {
  description?: string;
}

/**
 * The statement's text. It stays undefined until it is loaded or typed, so
 * saving a form that never had it leaves the stored description alone.
 */
export function DescriptionInput() {
  const { t } = useTranslation(["activity"]);
  const { control } = useFormContext<DescribedForm>();

  return (
    <FormField
      control={control}
      name="description"
      render={({ field }) => (
        <FormItem>
          <FormLabel>{t("activity:detail.description")}</FormLabel>
          <FormControl>
            {/* Multiline: a source's text can hold line breaks. */}
            <Textarea
              dir="auto"
              className="resize-none"
              rows={2}
              {...field}
              value={field.value ?? ""}
            />
          </FormControl>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}
