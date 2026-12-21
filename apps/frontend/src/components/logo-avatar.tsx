import type { CSSProperties } from "react";

import { Avatar, AvatarFallback, AvatarImage } from "@wealthfolio/ui/components/ui/avatar";
import type { Icon } from "@wealthfolio/ui/components/ui/icons";

import { iconTileTone } from "@/lib/account-type-icons";
import { cn } from "@/lib/utils";

interface LogoAvatarProps {
  /** A logo the user uploaded. */
  src?: string | null;
  /** The broker's own logo, a remote image, for when nothing was uploaded. */
  brokerLogo?: string | null;
  /** Shows without a logo, while one loads, and when it can't, such as offline. */
  icon: Icon;
  alt?: string;
  /** Sizes the tile, and the icon with `[&_svg]`. */
  className?: string;
}

/** An account's or institution's logo on a square tile, else its icon. */
export function LogoAvatar({
  src,
  brokerLogo,
  icon: FallbackIcon,
  alt = "",
  className,
}: LogoAvatarProps) {
  const image = src ?? brokerLogo;
  return (
    <Avatar className={cn("size-9 rounded-lg [&_svg]:size-5", className)}>
      {image ? (
        <AvatarImage
          src={image}
          alt={alt}
          className="rounded-none bg-white object-contain"
          style={src ? undefined : brokerLogoFill(image)}
        />
      ) : null}
      <AvatarFallback className={cn("rounded-none", iconTileTone)}>
        <FallbackIcon aria-hidden="true" />
      </AvatarFallback>
    </Avatar>
  );
}

/**
 * Fills the tile around a round broker logo with the logo's own colour: a spot near
 * its lower left edge, magnified. A logo that is see-through there keeps a white tile.
 */
function brokerLogoFill(logoUrl: string): CSSProperties {
  const logo = `url(${JSON.stringify(logoUrl)})`;
  return {
    // The logo itself is drawn over the fill, which would show as a thin line around it.
    background: `${logo} center / contain no-repeat, ${logo} 17.4% 82.6% / 2000% white`,
  };
}
