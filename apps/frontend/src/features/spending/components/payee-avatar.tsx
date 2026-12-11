import { Avatar, AvatarFallback, AvatarImage, getTickerLogoPaths } from "@wealthfolio/ui";

import { useEntityImage } from "@/lib/entity-image-registry";
import { cn } from "@/lib/utils";

import type { PayeeSummary } from "../types/payee";
import { CategoryIcon } from "./category-chips";

function initials(name: string): string {
  const words = name.split(/\s+/).filter(Boolean);
  const letters = words.length > 1 ? [words[0], words[words.length - 1]] : words;
  return letters
    .map((word) => [...word][0])
    .join("")
    .toUpperCase();
}

/**
 * A payee's uploaded logo, else its brand's logo, else its icon and colour, else
 * its initials.
 */
export function PayeeAvatar({
  payee,
  src,
  className,
}: {
  /** Without an ID, as for a brand or a payee being added, it has no uploaded logo. */
  payee: Pick<PayeeSummary, "name" | "brandLogo" | "icon" | "color"> & { id?: string };
  /** A chosen logo that is not saved yet, shown first. */
  src?: string;
  className?: string;
}) {
  const { id, name, brandLogo, icon, color } = payee;
  const uploaded = useEntityImage({ entityType: "payee", entityId: id, role: "logo" });
  const brand = brandLogo ? getTickerLogoPaths(brandLogo)[0] : undefined;
  // The brand's logo does not stand in while the uploaded one loads.
  const logo = src ?? (uploaded.ref ? uploaded.dataUri : brand);
  return (
    <Avatar className={cn("size-6 shrink-0", className)} aria-hidden="true">
      {logo && <AvatarImage src={logo} alt="" className="object-cover p-0" />}
      <AvatarFallback
        className="text-2xs font-medium"
        style={{
          backgroundColor: color ? `${color}1F` : "var(--muted)",
          color: color ?? "var(--muted-foreground)",
        }}
      >
        {icon ? <CategoryIcon icon={icon} className="size-3/5" /> : initials(name)}
      </AvatarFallback>
    </Avatar>
  );
}
