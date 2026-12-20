import { Icons } from "@wealthfolio/ui/components/ui/icons";

import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { LogoAvatar } from "@/components/logo-avatar";
import { useEntityImage } from "@/lib/entity-image-registry";
import { institutionName } from "@/lib/institution";
import type { Institution } from "@/lib/types";
import { cn } from "@/lib/utils";

/** An institution's uploaded logo, else the one Connect gives its broker, else a bank icon. */
export function InstitutionLogo({
  institution,
  src,
  className,
}: {
  institution: Pick<Institution, "id" | "name" | "logoUrl">;
  src?: string;
  className?: string;
}) {
  const uploaded = useEntityImage({
    entityType: "platform",
    entityId: institution.id,
    role: "logo",
  });
  return (
    <LogoAvatar
      src={src ?? uploaded.dataUri}
      brokerLogo={uploaded.ref ? undefined : institution.logoUrl}
      icon={Icons.Landmark}
      className={cn("[&_svg]:size-[55%]", className)}
    />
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
