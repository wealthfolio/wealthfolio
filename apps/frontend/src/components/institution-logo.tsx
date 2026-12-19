import { Avatar, AvatarFallback, AvatarImage } from "@wealthfolio/ui/components/ui/avatar";
import { Icons } from "@wealthfolio/ui/components/ui/icons";

import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { iconTileTone } from "@/lib/account-type-icons";
import { useEntityImage } from "@/lib/entity-image-registry";
import { institutionName } from "@/lib/institution";
import type { Institution } from "@/lib/types";
import { cn } from "@/lib/utils";

/** An institution's uploaded logo, else a bank icon. Never a remote logo. */
export function InstitutionLogo({
  institution,
  src,
  className,
}: {
  institution: Pick<Institution, "id" | "name">;
  src?: string;
  className?: string;
}) {
  const uploaded = useEntityImage({
    entityType: "platform",
    entityId: institution.id,
    role: "logo",
  });
  const image = src ?? uploaded.dataUri;
  return (
    <Avatar className={cn("shrink-0 rounded-lg", className)}>
      {image ? (
        <AvatarImage src={image} alt="" className="rounded-none bg-white object-contain" />
      ) : null}
      <AvatarFallback className={cn("rounded-lg", iconTileTone)}>
        <Icons.Landmark className="size-[55%]" />
      </AvatarFallback>
    </Avatar>
  );
}

export function InstitutionLogoDialog({
  institution,
  onClose,
}: {
  institution: Institution;
  onClose: () => void;
}) {
  return (
    <EntityImageDialog
      open
      onOpenChange={(open) => !open && onClose()}
      entityType="platform"
      entityId={institution.id}
      role="logo"
      description={institutionName(institution)}
      renderCurrent={(className) => (
        <InstitutionLogo institution={institution} className={cn("rounded-full", className)} />
      )}
      renderCandidate={(src, className) => (
        <InstitutionLogo
          institution={institution}
          src={src}
          className={cn("rounded-full", className)}
        />
      )}
    />
  );
}
