import type { Icon } from "@wealthfolio/ui/components/ui/icons";

import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { useAccountImage } from "@/lib/entity-image-registry";
import { cn } from "@/lib/utils";

/**
 * An icon on a muted tile, sized like a category's icon tile. Phone picker screens
 * enlarge it through its `icon-tile` slot.
 */
export function IconTile({ icon: TileIcon, className }: { icon: Icon; className?: string }) {
  return (
    <span
      data-slot="icon-tile"
      className={cn(
        "bg-muted text-muted-foreground flex h-6 w-6 shrink-0 items-center justify-center rounded-md",
        className,
      )}
      aria-hidden="true"
    >
      <TileIcon className="h-3.5 w-3.5" />
    </span>
  );
}

/**
 * An account's uploaded logo, else its platform's uploaded logo, else its type
 * icon, on a muted tile.
 */
export function AccountTypeIconTile({
  accountType,
  accountId,
  platformId,
  className,
}: {
  accountType: string | null | undefined;
  accountId?: string | null;
  platformId?: string | null;
  className?: string;
}) {
  const image = useAccountImage(accountId, platformId);
  if (image) {
    return (
      <span
        data-slot="icon-tile"
        className={cn(
          "flex h-6 w-6 shrink-0 items-center justify-center overflow-hidden rounded-md bg-white",
          className,
        )}
        aria-hidden="true"
      >
        <img src={image} alt="" className="size-full object-contain" />
      </span>
    );
  }
  return <IconTile icon={getAccountTypeIcon(accountType)} className={className} />;
}
