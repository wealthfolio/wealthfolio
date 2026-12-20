import type { Icon } from "@wealthfolio/ui/components/ui/icons";

import { LogoAvatar } from "@/components/logo-avatar";
import { getAccountTypeIcon, iconTileTone } from "@/lib/account-type-icons";
import { useAccountImage } from "@/lib/entity-image-registry";
import { cn } from "@/lib/utils";

/**
 * An icon on a tinted tile, sized like a category's icon tile. Phone picker screens
 * enlarge it through its `icon-tile` slot.
 */
export function IconTile({ icon: TileIcon, className }: { icon: Icon; className?: string }) {
  return (
    <span
      data-slot="icon-tile"
      className={cn(
        "flex h-6 w-6 shrink-0 items-center justify-center rounded-md",
        iconTileTone,
        className,
      )}
      aria-hidden="true"
    >
      <TileIcon className="h-3.5 w-3.5" />
    </span>
  );
}

/**
 * An account's uploaded logo, else its platform's uploaded logo, else the broker
 * logo it is given, else its type icon.
 */
export function AccountTypeIconTile({
  accountType,
  accountId,
  platformId,
  brokerLogo,
  className,
}: {
  accountType: string | null | undefined;
  accountId?: string | null;
  platformId?: string | null;
  /** A remote image. Without it, no logo is requested from the network. */
  brokerLogo?: string;
  className?: string;
}) {
  const uploaded = useAccountImage(accountId, platformId);
  if (uploaded.dataUri) {
    return (
      <span
        data-slot="icon-tile"
        className={cn(
          "flex h-6 w-6 shrink-0 items-center justify-center overflow-hidden rounded-md bg-white",
          className,
        )}
        aria-hidden="true"
      >
        <img src={uploaded.dataUri} alt="" className="size-full object-contain" />
      </span>
    );
  }
  const TileIcon = getAccountTypeIcon(accountType);
  if (brokerLogo && !uploaded.ref) {
    return (
      <LogoAvatar
        brokerLogo={brokerLogo}
        icon={TileIcon}
        className={cn("size-6 rounded-md [&_svg]:size-3.5", className)}
      />
    );
  }
  return <IconTile icon={TileIcon} className={className} />;
}
