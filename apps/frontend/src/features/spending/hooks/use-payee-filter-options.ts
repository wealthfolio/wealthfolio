import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { useNameComparator } from "@/hooks/use-name-comparator";

import { NO_PAYEE_FILTER } from "../lib/payee";
import { usePayees } from "./use-payees";

/** The choices of a payee filter: no payee, then each payee by name. */
export function usePayeeFilterOptions(): { value: string; label: string }[] {
  const { t } = useTranslation();
  const { data: payees } = usePayees();
  const compareNames = useNameComparator();
  return useMemo(
    () => [
      { value: NO_PAYEE_FILTER, label: t("spending:payees.clear") },
      ...(payees ?? [])
        .map((payee) => ({ value: payee.id, label: payee.name }))
        .sort((a, b) => compareNames(a.label, b.label)),
    ],
    [payees, compareNames, t],
  );
}
