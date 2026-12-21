import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import {
  isKeyboardEventComposing,
  ResponsiveSelect,
  type ResponsiveSelectOption,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router-dom";

import { createInstitution } from "@/adapters";
import { DiscardChangesDialog } from "@/components/discard-changes-dialog";
import { InstitutionLogo } from "@/components/institution-logo";
import { useInstitutions } from "@/hooks/use-institutions";
import { institutionName, MAX_INSTITUTION_NAME_LENGTH } from "@/lib/institution";
import { QueryKeys } from "@/lib/query-keys";
import type { Institution } from "@/lib/types";

const INSTITUTIONS_PATH = "/settings/accounts/institutions";
const NO_INSTITUTION = "__none__";
const NEW_INSTITUTION = "__new__";
const createPlatformKey = (formId: string) => [QueryKeys.PLATFORMS, "create", formId];

/** True while this form is adding a new institution. */
export function useIsCreatingInstitution(formId: string) {
  return useIsMutating({ mutationKey: createPlatformKey(formId) }) > 0;
}

export interface InstitutionFieldProps {
  /** The form this field is in, as passed to `useIsCreatingInstitution`. */
  formId: string;
  /** The linked institution's id, or null. */
  value: string | null | undefined;
  onChange: (platformId: string | null) => void;
  /** A broker-synced account: its broker sets the institution, shown only. */
  readOnly?: boolean;
  /** The form has edits: ask before leaving it for the Institutions page. */
  hasUnsavedChanges?: boolean;
  /** Closes the form on leaving it. */
  onLeave?: () => void;
}

/**
 * Picks the account's institution or creates a new one inline. The Institutions
 * page has the rest; its link leaves the form this field is in.
 */
export function InstitutionField({
  formId,
  value,
  onChange,
  readOnly = false,
  hasUnsavedChanges = false,
  onLeave,
}: InstitutionFieldProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [confirmingLeave, setConfirmingLeave] = useState(false);
  const queryClient = useQueryClient();
  const { data: platforms = [] } = useInstitutions();
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");

  const selected = platforms.find((platform) => platform.id === value);
  const options: ResponsiveSelectOption[] = useMemo(
    () => [
      { value: NO_INSTITUTION, label: t("settings:accounts.form_institution_none") },
      ...[...platforms]
        .sort((a, b) => institutionName(a).localeCompare(institutionName(b)))
        .map((platform) => ({ value: platform.id, label: institutionName(platform) })),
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
      <div className="flex items-baseline justify-between gap-2">
        <Label htmlFor="account-institution">
          {t("account:institution")}
          {!readOnly && (
            <span className="text-muted-foreground ms-1 text-xs font-normal">
              {t("settings:accounts.form_optional")}
            </span>
          )}
        </Label>
        <Link
          to={INSTITUTIONS_PATH}
          className="text-muted-foreground hover:text-foreground text-xs underline-offset-4 hover:underline"
          onClick={(event) => {
            if (hasUnsavedChanges || (creating && newName.trim())) {
              event.preventDefault();
              setConfirmingLeave(true);
            } else {
              onLeave?.();
            }
          }}
        >
          {t("settings:institutions.manage")}
        </Link>
        <DiscardChangesDialog
          open={confirmingLeave}
          onOpenChange={setConfirmingLeave}
          onDiscard={() => {
            onLeave?.();
            void navigate(INSTITUTIONS_PATH);
          }}
        />
      </div>
      <div className="flex items-center gap-2">
        {selected ? <InstitutionLogo institution={selected} className="size-9" /> : null}
        <div className="min-w-0 flex-1">
          {readOnly ? (
            <Input
              id="account-institution"
              value={selected ? institutionName(selected) : ""}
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
      </div>
      {creating && !readOnly ? (
        <div className="flex items-center gap-2">
          <Input
            autoFocus
            data-testid="institution-new-name"
            placeholder={t("account:institution_placeholder")}
            value={newName}
            maxLength={MAX_INSTITUTION_NAME_LENGTH}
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
    </div>
  );
}
