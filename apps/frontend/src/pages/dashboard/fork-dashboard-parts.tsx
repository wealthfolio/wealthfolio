// Fork: small components used by the dashboard's fork hooks (see
// fork-dashboard.ts and fork-accounts-summary.ts).
import { ManagedValueEdit } from "@/components/managed-value-edit";
import type { Holding } from "@/lib/types";
import { PrivacyAmount } from "@wealthfolio/ui";

export function AccountTotalValue({
  managed,
  value,
  currency,
}: {
  managed?: Holding[] | null;
  value: number;
  currency: string;
}) {
  return managed ? (
    <ManagedValueEdit holdings={managed} value={value} currency={currency} />
  ) : (
    <PrivacyAmount value={value} currency={currency} />
  );
}
