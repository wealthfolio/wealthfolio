import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { AlternativeAssetHolding } from "@/lib/types";
import { AmountDisplay } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { useTranslation } from "react-i18next";
import {
  HOLDING_PHONE_ROW_CLASS,
  HoldingPhonePerformance,
  HoldingPhoneRowContent,
} from "./holding-phone-row";

interface AlternativeHoldingsListMobileProps {
  holdings: AlternativeAssetHolding[];
  isLoading: boolean;
  onRowClick?: (holding: AlternativeAssetHolding) => void;
}

export function AlternativeHoldingsListMobile({
  holdings,
  isLoading,
  onRowClick,
}: AlternativeHoldingsListMobileProps) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();

  if (isLoading) {
    return (
      <div className="space-y-2">
        <Skeleton className="h-14 w-full rounded-lg" />
        <Skeleton className="h-14 w-full rounded-lg" />
        <Skeleton className="h-14 w-full rounded-lg" />
      </div>
    );
  }

  if (!holdings || holdings.length === 0) {
    return null;
  }

  const sorted = [...holdings].sort(
    (a, b) => parseFloat(b.marketValue) - parseFloat(a.marketValue),
  );

  return (
    <Card className="overflow-hidden">
      {sorted.map((holding) => {
        const gain = holding.unrealizedGain ? parseFloat(holding.unrealizedGain) : null;
        const gainPct = holding.unrealizedGainPct ? parseFloat(holding.unrealizedGainPct) : null;

        return (
          <button
            key={holding.id}
            type="button"
            className={HOLDING_PHONE_ROW_CLASS}
            onClick={() => onRowClick?.(holding)}
          >
            <HoldingPhoneRowContent
              avatar={
                <span className="bg-muted flex size-8 shrink-0 items-center justify-center rounded-full">
                  <AssetKindIcon kind={holding.kind} size={16} />
                </span>
              }
              title={holding.name}
              subtitle={t(`asset:altContent.kind.${holding.kind.toLowerCase()}`, {
                defaultValue: holding.kind,
              })}
              value={
                <AmountDisplay
                  value={parseFloat(holding.marketValue)}
                  currency={holding.currency}
                  isHidden={isBalanceHidden}
                />
              }
              performance={
                gain !== null &&
                gainPct !== null && (
                  <HoldingPhonePerformance
                    amount={gain}
                    percent={gainPct}
                    currency={holding.currency}
                    isHidden={isBalanceHidden}
                  />
                )
              }
            />
          </button>
        );
      })}
    </Card>
  );
}

function AssetKindIcon({ kind, size = 20 }: { kind: string; size?: number }) {
  switch (kind.toLowerCase()) {
    case "property":
      return <Icons.RealEstateDuotone size={size} />;
    case "vehicle":
      return <Icons.VehicleDuotone size={size} />;
    case "collectible":
      return <Icons.CollectibleDuotone size={size} />;
    case "precious":
      return <Icons.PreciousDuotone size={size} />;
    case "liability":
      return <Icons.LiabilityDuotone size={size} />;
    default:
      return <Icons.OtherAssetDuotone size={size} />;
  }
}
