import { ResponsiveSelect } from "@wealthfolio/ui";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { useId } from "react";
import { useTranslation } from "react-i18next";

import type { ActivityDetails } from "@/lib/types";
import { cn } from "@/lib/utils";
import type { PickerActivityType } from "../config/activity-form-config";
import { mapActivityTypeToPicker } from "../utils";
import { excludedTypeChanges } from "../utils/type-change";
import { CHANGEABLE_ACTIVITY_TYPES } from "./activity-type-picker";

interface ActivityTypeFieldProps {
  activity: Partial<ActivityDetails>;
  accountType?: string;
  /** Restricts the types it offers. Defaults to all types. */
  allowedTypes?: readonly string[];
  value: PickerActivityType;
  onChange: (type: PickerActivityType) => void;
  disabled?: boolean;
}

/**
 * A saved activity's type on a phone: a row above the form's cards, since it decides which
 * ones follow, that opens the list of types.
 */
export function ActivityTypeField({
  activity,
  accountType,
  allowedTypes,
  value,
  onChange,
  disabled,
}: ActivityTypeFieldProps) {
  const { t } = useTranslation();
  const id = useId();
  const storedType = mapActivityTypeToPicker(activity.activityType, activity.subtype);
  const excluded = excludedTypeChanges(activity, accountType);
  // The saved type is always listed, even one that nothing else can become.
  const options = CHANGEABLE_ACTIVITY_TYPES.filter(
    (type) =>
      type.value === storedType ||
      (type.value !== "ADJUSTMENT" &&
        (!allowedTypes || allowedTypes.includes(type.value)) &&
        !excluded.includes(type.value)),
  ).map((type) => ({ value: type.value as string, label: t(type.labelKey) }));

  return (
    <div className="relative">
      <Label
        htmlFor={id}
        className="pointer-events-none absolute start-4 top-1/2 z-10 max-w-[45%] -translate-y-1/2 truncate text-base font-medium"
      >
        {t("activity:activity_type")}
      </Label>
      <ResponsiveSelect
        id={id}
        value={value}
        onValueChange={(type) => {
          if (type !== value) onChange(type as PickerActivityType);
        }}
        options={options}
        sheetTitle={t("activity:change_type")}
        triggerClassName={cn(cardSurfaceClassName, "h-13 justify-end ps-[50%] pe-4")}
        disabled={disabled}
      />
    </div>
  );
}
