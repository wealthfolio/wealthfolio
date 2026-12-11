import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { TickerAvatar } from "@/components/ticker-avatar";
import { AssetLogoPreview } from "./asset-logo-preview";

export interface AssetLogoDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  assetId: string;
  symbol: string;
  exchangeMic?: string | null;
  instrumentType?: string | null;
  name?: string | null;
}

/** The upload dialog for an asset's logo, previewed where holdings show it. */
export function AssetLogoDialog({
  open,
  onOpenChange,
  assetId,
  symbol,
  exchangeMic,
  instrumentType,
  name,
}: AssetLogoDialogProps) {
  return (
    <EntityImageDialog
      open={open}
      onOpenChange={onOpenChange}
      entityType="asset"
      entityId={assetId}
      role="logo"
      description={name ? `${symbol} · ${name}` : symbol}
      displayCode={symbol}
      renderCurrent={(className) => (
        <TickerAvatar
          symbol={symbol}
          exchangeMic={exchangeMic}
          instrumentType={instrumentType}
          assetId={assetId}
          className={className}
        />
      )}
      renderCandidate={(src, className) => (
        <TickerAvatar
          symbol={symbol}
          exchangeMic={exchangeMic}
          instrumentType={instrumentType}
          src={src}
          className={className}
        />
      )}
      renderPreview={(src) => (
        <AssetLogoPreview
          assetId={assetId}
          symbol={symbol}
          exchangeMic={exchangeMic}
          instrumentType={instrumentType}
          name={name}
          src={src}
        />
      )}
    />
  );
}
