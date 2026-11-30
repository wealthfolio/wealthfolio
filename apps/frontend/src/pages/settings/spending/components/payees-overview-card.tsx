import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { usePayees, usePayeeUsage } from "@/features/spending/hooks/use-payees";

import { OverviewCard, type OverviewChip } from "./overview-card";

export function PayeesOverviewCard() {
  const { t } = useTranslation();
  const { data: payees = [], isLoading, isError } = usePayees();
  const { data: usage } = usePayeeUsage();

  // The most used first; by name until the counts load.
  const chips = useMemo<OverviewChip[]>(() => {
    const count = (id: string) => usage?.get(id)?.transactionCount ?? 0;
    return [...payees]
      .sort((a, b) => count(b.id) - count(a.id))
      .map(({ id, name, color }) => ({ id, name, color }));
  }, [payees, usage]);

  return (
    <OverviewCard
      title={t("spending:payees.title")}
      description={t("spending:payees.description")}
      chips={chips}
      manageHref="/settings/spending/payees"
      emptyTitle={t("spending:payees.none")}
      emptyDescription={t("spending:payees.emptyDescription")}
      emptyCtaLabel={t("spending:payees.addAction")}
      isLoading={isLoading}
      isError={isError}
      errorTitle={t("spending:payees.loadError")}
      chipShape="tag"
      maxVisible={12}
    />
  );
}
