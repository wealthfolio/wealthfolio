import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  isKeyboardEventComposing,
  ResponsiveSelect,
  type ResponsiveSelectOption,
} from "@wealthfolio/ui";
import { Avatar, AvatarFallback, AvatarImage } from "@wealthfolio/ui/components/ui/avatar";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { createInstitution, getInstitutions } from "@/adapters";
import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { useEntityImage } from "@/lib/entity-image-registry";
import { QueryKeys } from "@/lib/query-keys";
import type { Institution } from "@/lib/types";
import { cn } from "@/lib/utils";

const NO_INSTITUTION = "__none__";
const NEW_INSTITUTION = "__new__";
const createPlatformKey = (formId: string) => [QueryKeys.PLATFORMS, "create", formId];

/** True while this form is adding a new institution. */
export function useIsCreatingInstitution(formId: string) {
  return useIsMutating({ mutationKey: createPlatformKey(formId) }) > 0;
}

const platformName = (platform: Institution) => platform.name?.trim() || platform.id;

/** An institution's uploaded logo, else its initial. Never a remote logo. */
function InstitutionLogo({
  platform,
  src,
  className,
}: {
  platform: Institution;
  src?: string;
  className?: string;
}) {
  const uploaded = useEntityImage({ entityType: "platform", entityId: platform.id, role: "logo" });
  const image = src ?? uploaded.dataUri;
  return (
    <Avatar className={cn("shrink-0 rounded-lg", className)}>
      {image ? <AvatarImage src={image} alt="" className="bg-white object-contain p-1" /> : null}
      <AvatarFallback className="bg-muted text-muted-foreground rounded-lg">
        {platformName(platform).charAt(0).toUpperCase()}
      </AvatarFallback>
    </Avatar>
  );
}

export interface InstitutionFieldProps {
  /** The form this field is in, as passed to `useIsCreatingInstitution`. */
  formId: string;
  /** The linked institution's id, or null. */
  value: string | null | undefined;
  onChange: (platformId: string | null) => void;
  /** A broker-synced account: its broker sets the institution, shown only. */
  readOnly?: boolean;
}

/**
 * Picks the account's institution, creates a new one inline, and opens the
 * institution's logo upload.
 */
export function InstitutionField({
  formId,
  value,
  onChange,
  readOnly = false,
}: InstitutionFieldProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: platforms = [] } = useQuery({
    queryKey: [QueryKeys.PLATFORMS],
    queryFn: getInstitutions,
  });
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");
  const [logoOpen, setLogoOpen] = useState(false);

  const selected = platforms.find((platform) => platform.id === value);
  const options: ResponsiveSelectOption[] = useMemo(
    () => [
      { value: NO_INSTITUTION, label: t("settings:accounts.form_institution_none") },
      ...[...platforms]
        .sort((a, b) => platformName(a).localeCompare(platformName(b)))
        .map((platform) => ({ value: platform.id, label: platformName(platform) })),
      { value: NEW_INSTITUTION, label: t("settings:accounts.form_institution_new") },
    ],
    [platforms, t],
  );

  const create = useMutation({
    mutationKey: createPlatformKey(formId),
    mutationFn: (name: string) => createInstitution(name),
    onSuccess: (platform) => {
      queryClient.setQueryData<Institution[]>([QueryKeys.PLATFORMS], (previous = []) => [
        ...previous.filter((entry) => entry.id !== platform.id),
        platform,
      ]);
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.PLATFORMS] });
      onChange(platform.id);
      setCreating(false);
      setNewName("");
    },
    onError: (error) => {
      toast({
        title: t("settings:accounts.form_institution_create_failed"),
        description: error instanceof Error ? error.message : String(error),
        variant: "destructive",
      });
    },
  });

  const submitNew = () => {
    if (newName.trim() && !create.isPending) create.mutate(newName);
  };

  return (
    <div className="grid gap-2" data-testid="institution-field">
      <Label htmlFor="account-institution">{t("account:institution")}</Label>
      <div className="flex items-center gap-2">
        {selected ? <InstitutionLogo platform={selected} className="size-9" /> : null}
        <div className="min-w-0 flex-1">
          {readOnly ? (
            <Input
              id="account-institution"
              value={selected ? platformName(selected) : ""}
              readOnly
              disabled
            />
          ) : (
            <ResponsiveSelect
              id="account-institution"
              aria-label={t("account:institution")}
              value={creating ? NEW_INSTITUTION : (value ?? NO_INSTITUTION)}
              onValueChange={(next) => {
                if (next === NEW_INSTITUTION) {
                  setCreating(true);
                  return;
                }
                setCreating(false);
                onChange(next === NO_INSTITUTION ? null : next);
              }}
              options={options}
              disabled={create.isPending}
              sheetTitle={t("account:institution")}
            />
          )}
        </div>
        {selected ? (
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label={t("common:image.title_platform")}
            title={t("common:image.title_platform")}
            data-testid="institution-logo-button"
            // Adding an institution selects it, which would change the open dialog's target.
            disabled={create.isPending}
            onClick={() => setLogoOpen(true)}
          >
            <Icons.ImageUp className="size-4" />
          </Button>
        ) : null}
      </div>
      {creating && !readOnly ? (
        <div className="flex items-center gap-2">
          <Input
            autoFocus
            data-testid="institution-new-name"
            placeholder={t("account:institution_placeholder")}
            value={newName}
            maxLength={100}
            // Read-only, not disabled, so it keeps focus if adding fails.
            readOnly={create.isPending}
            onChange={(event) => setNewName(event.target.value)}
            onKeyDown={(event) => {
              if (isKeyboardEventComposing(event.nativeEvent)) return;
              // Enter adds the institution instead of submitting the account form.
              if (event.key === "Enter") {
                event.preventDefault();
                submitNew();
              }
            }}
          />
          <Button
            type="button"
            disabled={!newName.trim() || create.isPending}
            aria-busy={create.isPending}
            onClick={submitNew}
            data-testid="institution-new-add"
          >
            {t("settings:accounts.form_institution_add")}
          </Button>
        </div>
      ) : null}
      <p className="text-muted-foreground text-sm">
        {readOnly
          ? t("settings:accounts.form_institution_synced")
          : t("settings:accounts.form_institution_hint")}
      </p>
      {logoOpen && selected ? (
        <EntityImageDialog
          open
          onOpenChange={setLogoOpen}
          entityType="platform"
          entityId={selected.id}
          role="logo"
          description={platformName(selected)}
          renderCurrent={(className) => (
            <InstitutionLogo platform={selected} className={cn("rounded-full", className)} />
          )}
          renderCandidate={(src, className) => (
            <InstitutionLogo
              platform={selected}
              src={src}
              className={cn("rounded-full", className)}
            />
          )}
        />
      ) : null}
    </div>
  );
}
