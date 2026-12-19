import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { InstitutionLogo, InstitutionLogoDialog } from "@/components/institution-logo";
import { useInstitutionMutations } from "@/hooks/use-institutions";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { institutionName, isUserInstitution, MAX_INSTITUTION_NAME_LENGTH } from "@/lib/institution";
import type { Institution } from "@/lib/types";

/** Edits an institution, or adds one when there is none. Its logo saves in its own dialog. */
export function InstitutionFormDialog({
  institution,
  institutions,
  onClose,
}: {
  institution?: Institution;
  institutions: Institution[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const { create, rename } = useInstitutionMutations();
  const pending = create.isPending || rename.isPending;
  const [name, setName] = useState(institution ? institutionName(institution) : "");
  const [logoOpen, setLogoOpen] = useState(false);
  const trimmed = name.trim();
  const nameTaken = institutions.some(
    (other) =>
      other.id !== institution?.id &&
      isUserInstitution(other) &&
      institutionName(other).toLowerCase() === trimmed.toLowerCase(),
  );
  const canSave = !pending && trimmed !== "" && !nameTaken;

  const save = async () => {
    try {
      if (!institution) await create.mutateAsync(trimmed);
      else if (trimmed !== institutionName(institution)) {
        await rename.mutateAsync({ id: institution.id, name: trimmed });
      }
      onClose();
    } catch (error) {
      // The dialog stays open to try again.
      toast({
        title: t("settings:institutions.save_failed"),
        description: error instanceof Error ? error.message : String(error),
        variant: "destructive",
      });
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !pending && onClose()}
      useIsMobile={useIsMobileViewport}
    >
      <DialogContent className="sm:max-w-md">
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (canSave) void save();
          }}
        >
          <DialogHeader>
            <DialogTitle>
              {institution ? t("settings:institutions.edit") : t("settings:institutions.add")}
            </DialogTitle>
          </DialogHeader>
          {/* A new institution has no id to keep a logo under yet. */}
          {institution && (
            <div className="flex items-center gap-3">
              <InstitutionLogo institution={institution} className="size-14" />
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={pending}
                onClick={() => setLogoOpen(true)}
              >
                {t("common:image.change_logo")}
              </Button>
            </div>
          )}
          <div className="grid gap-2">
            <Label htmlFor={`${id}-name`}>{t("common:name")}</Label>
            <Input
              id={`${id}-name`}
              dir="auto"
              autoFocus
              value={name}
              maxLength={MAX_INSTITUTION_NAME_LENGTH}
              placeholder={t("account:institution_placeholder")}
              readOnly={pending}
              aria-invalid={nameTaken}
              aria-describedby={nameTaken ? `${id}-taken` : undefined}
              onChange={(event) => setName(event.target.value)}
            />
            {nameTaken && (
              <p id={`${id}-taken`} role="alert" className="text-destructive text-xs">
                {t("settings:institutions.name_taken")}
              </p>
            )}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" disabled={pending} onClick={onClose}>
              {t("common:cancel")}
            </Button>
            <Button type="submit" disabled={!canSave}>
              {institution ? t("common:save") : t("common:add")}
            </Button>
          </DialogFooter>
        </form>
        {institution && logoOpen && (
          <InstitutionLogoDialog institution={institution} onClose={() => setLogoOpen(false)} />
        )}
      </DialogContent>
    </Dialog>
  );
}
