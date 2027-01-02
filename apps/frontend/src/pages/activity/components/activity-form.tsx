import { DiscardChangesDialog } from "@/components/discard-changes-dialog";
import { ExternalLink } from "@/components/external-link";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { useAmountFormatting } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui/components/ui/sheet";
import { Spinner } from "@wealthfolio/ui/components/ui/spinner";
import type { ActivityDetails } from "@/lib/types";
import { restrictionAllowsType } from "@/lib/activity-restrictions";
import { isLiabilityAccountType } from "@/lib/constants";
import { useState, useCallback, useMemo, useRef, type SyntheticEvent } from "react";
import { useTranslation } from "react-i18next";
import { ActivityTypeField } from "./activity-type-field";
import { ActivityTypePicker } from "./activity-type-picker";
import { ActivityFormRenderer } from "./activity-form-renderer";
import { CashActivityReclassification } from "./cash-activity-reclassification";
import { RelinkDuplicateResolutionPanel } from "@/features/wealthfolio-connect/components/relink-duplicate-resolution-panel";
import type { AccountSelectOption } from "./forms/fields";
import {
  OpenActivityFormContext,
  type OpenActivityForm,
} from "./forms/fields/activity-form-provider";
import { useActivityForm } from "../hooks/use-activity-form";
import { mapActivityTypeToPicker } from "../utils/activity-form-utils";
import { isConversionActivity } from "../utils/conversion-counterpart";
import {
  chargesDroppedByTypeChange,
  excludedTypeChanges,
  typeChangeDropsAsset,
} from "../utils/type-change";
import { hasActivityForm, type PickerActivityType } from "../config/activity-form-config";

// Re-export for consumers
export type { AccountSelectOption };

function transferAllowsAccount(account: AccountSelectOption): boolean {
  return (
    restrictionAllowsType(account.restrictionLevel, "TRANSFER") ||
    isLiabilityAccountType(account.accountType)
  );
}

interface ActivityFormProps {
  accounts: AccountSelectOption[];
  /**
   * Full active-account list for the Transfer form's From/To selectors. Unlike
   * `accounts` (which the Spending split may narrow to investment accounts), a
   * transfer can target any account, so its counterparties are drawn from this.
   */
  transferAccounts?: AccountSelectOption[];
  activity?: Partial<ActivityDetails>;
  open?: boolean;
  onClose?: () => void;
  /**
   * When true, hides the type picker while creating (the caller has already
   * determined the type). Editing still offers "Change type", so a stored type
   * can be corrected.
   */
  hidePicker?: boolean;
  /** Restricts the types the picker offers. Defaults to all types. */
  allowedTypes?: readonly string[];
  /**
   * The phone form opens this one to save a changed type: it starts on `type`, and
   * choosing the saved type again calls `onKeep` to go back.
   */
  phoneTypeChange?: { type: PickerActivityType; onKeep: () => void };
}

export function ActivityForm({
  accounts,
  transferAccounts,
  activity,
  open,
  onClose,
  hidePicker,
  allowedTypes,
  phoneTypeChange,
}: ActivityFormProps) {
  const { t } = useTranslation();
  const amountFormatting = useAmountFormatting();
  // Derive the editing state and stored type from activity prop
  const isEditing = !!activity?.id;
  const storedType: PickerActivityType | undefined = mapActivityTypeToPicker(
    activity?.activityType,
    activity?.subtype,
  );

  // Not every persisted type has an editor. Sync stores a needs-review row as
  // UNKNOWN, which carries no classification and so has no fields to edit, so
  // pinning the stored type would leave uneditable exactly the rows whose whole
  // point is that a user has to reclassify them. Offer the picker for those.
  const storedTypeIsEditable = hasActivityForm(storedType);

  // A picked replacement type belongs to the row it was picked for: scoping it
  // to the activity means opening a different row starts unpicked instead of
  // inheriting the previous row's choice.
  const [pick, setPick] = useState<
    { activityId: string | undefined; type: PickerActivityType } | undefined
  >(phoneTypeChange && { activityId: activity?.id, type: phoneTypeChange.type });
  const pickedType = pick && pick.activityId === activity?.id ? pick.type : undefined;
  const handleSelectType = useCallback(
    (type: PickerActivityType) => setPick({ activityId: activity?.id, type }),
    [activity?.id],
  );

  // The stored type stands unless it has no editor, in which case the user's
  // pick stands in for it.
  const effectiveSelectedType = pickedType ?? (storedTypeIsEditable ? storedType : undefined);

  // "Change type" opens the picker for a row whose stored type does have an
  // editor. Like the pick, it belongs to the row it was opened for.
  const [changeTypeFor, setChangeTypeFor] = useState<string | undefined>(
    phoneTypeChange && activity?.id,
  );
  const changingType = isEditing && changeTypeFor === activity?.id;
  // A row of a linked conversion can't change type on its own: its other leg
  // would lose its pair, so the save would be refused. It keeps the conversion form.
  const canChangeType = isEditing && storedTypeIsEditable && !isConversionActivity(activity);
  const showPicker = isEditing ? !storedTypeIsEditable || changingType : !hidePicker;
  const accountType = accounts.find(
    (account) => account.value === activity?.accountId,
  )?.accountType;
  const changeTypeExcluded = changingType ? excludedTypeChanges(activity, accountType) : undefined;
  const handleCancelChangeType = useCallback(() => {
    setChangeTypeFor(undefined);
    setPick(undefined);
  }, []);

  const typeChanged =
    isEditing && storedTypeIsEditable && !!pickedType && pickedType !== storedType;
  const leavesLinkedTransfer =
    typeChanged &&
    storedType === "TRANSFER" &&
    !!activity?.sourceGroupId &&
    pickedType !== "TRANSFER";
  const becomesTransfer = typeChanged && pickedType === "TRANSFER";
  // What the save removes because the new form has no field for it.
  const droppedCharges =
    typeChanged && pickedType
      ? chargesDroppedByTypeChange(activity, pickedType).filter((charge) => charge.notice)
      : [];
  const dropsAsset = typeChanged && !!pickedType && typeChangeDropsAsset(activity, pickedType);

  // Filter accounts by selected activity type (exclude HOLDINGS accounts for unsupported types).
  // Transfers use the full account list so spending/saving accounts are valid counterparties.
  const filteredAccounts = useMemo(() => {
    const base =
      effectiveSelectedType === "TRANSFER" && transferAccounts ? transferAccounts : accounts;
    if (!effectiveSelectedType) return base;
    const currentAccountId = isEditing ? activity?.accountId : undefined;
    if (effectiveSelectedType === "TRANSFER") {
      return base.filter(
        (account) => account.value === currentAccountId || transferAllowsAccount(account),
      );
    }
    return base.filter(
      (account) =>
        account.value === currentAccountId ||
        restrictionAllowsType(account.restrictionLevel, effectiveSelectedType),
    );
  }, [accounts, transferAccounts, effectiveSelectedType, isEditing, activity?.accountId]);

  // Every way out (Cancel, a save, a reclassification, dismissing the sheet)
  // drops the pending type change: callers keep the form mounted, so reopening
  // the row must not bring back a type that was never saved.
  const closeForm = useCallback(() => {
    setPick(undefined);
    setChangeTypeFor(undefined);
    onClose?.();
  }, [onClose]);

  // Use the activity form hook with the effective type
  const { defaultValues, isLoading, isError, error, handleSubmit } = useActivityForm({
    accounts: filteredAccounts,
    activity,
    selectedType: effectiveSelectedType,
    typeChosen: changingType && !!pickedType,
    onSuccess: closeForm,
  });

  const contentRef = useRef<HTMLDivElement>(null);
  const openForm = useRef<OpenActivityForm>(null);
  // Forms fill in some of their own fields as they open, so dirty fields don't tell
  // what the user typed.
  const handleTouch = (event: SyntheticEvent) => {
    const form = openForm.current;
    if (form && (event.target as Element).closest("form")) form.untouched ??= form.values();
  };
  const hasTypedInput = () => {
    const form = openForm.current;
    return form?.untouched !== undefined && form.values() !== form.untouched;
  };
  /** What the phone does once the user agrees to lose what isn't saved. */
  const [discardThen, setDiscardThen] = useState<(() => void) | undefined>(undefined);
  const handleOpenChange = useCallback(
    (isOpen: boolean) => {
      if (isOpen) return;
      // As in the phone's own form, a changed type alone is worth asking about.
      if (phoneTypeChange) setDiscardThen(() => closeForm);
      else closeForm();
    },
    [closeForm, phoneTypeChange],
  );
  const handlePhoneTypeChange = (type: PickerActivityType) => {
    const change = () => (type === storedType ? phoneTypeChange?.onKeep() : handleSelectType(type));
    // Each type has its own form, which starts from the saved row.
    if (hasTypedInput()) setDiscardThen(() => change);
    else change();
  };

  return (
    <OpenActivityFormContext value={openForm}>
      <Sheet open={open} onOpenChange={handleOpenChange}>
        <SheetContent
          data-testid="activity-form-dialog"
          side={phoneTypeChange ? "bottom" : undefined}
          className={
            phoneTypeChange
              ? // As tall as it can be, so the type's row stays where it is as the fields change.
                // The safe area is part of a bottom sheet's height.
                "mx-1 flex h-[calc(var(--overlay-max-height)+var(--sheet-safe-bottom,0px))] flex-col overflow-hidden rounded-t-4xl p-0 [--overlay-max-height:90dvh]"
              : "flex w-full flex-col overflow-hidden sm:max-w-[39.0625rem]"
          }
        >
          {phoneTypeChange ? (
            <SheetHeader floating className="shrink-0 px-6 py-4">
              <div className="flex flex-col items-center space-y-2">
                <SheetTitle>{t("activity:mobile_update_activity")}</SheetTitle>
                <SheetDescription>{t("activity:mobile_form.update_details")}</SheetDescription>
              </div>
            </SheetHeader>
          ) : (
            <SheetHeader>
              <SheetTitle>
                {isEditing ? t("activity:mobile_update_activity") : t("activity:add_activity")}
              </SheetTitle>
              <SheetDescription>
                {isEditing
                  ? t("activity:update_transaction_desc")
                  : t("activity:record_transaction_desc")}{" "}
                <ExternalLink
                  href="https://wealthfolio.app/docs/concepts/activity-types"
                  className="underline"
                >
                  {t("activity:learn_more")}
                </ExternalLink>
              </SheetDescription>
            </SheetHeader>
          )}

          <div
            ref={contentRef}
            onFocusCapture={handleTouch}
            onPointerDownCapture={handleTouch}
            className={
              phoneTypeChange
                ? // Laid out as the phone's own form, whose buttons are below what scrolls:
                  // the last row of each form here is its buttons. isolate keeps it all under the header.
                  "form-mobile-spacing isolate min-h-0 flex-1 scroll-pt-(--sheet-header-height) scroll-pb-12 overflow-y-auto px-4 pt-[calc(var(--sheet-header-height)+1rem)] pb-8 [&_form>:last-child]:hidden"
                : "flex-1 space-y-6 overflow-y-auto py-4"
            }
          >
            {phoneTypeChange && activity && effectiveSelectedType ? (
              <ActivityTypeField
                activity={activity}
                accountType={accountType}
                allowedTypes={allowedTypes}
                value={effectiveSelectedType}
                onChange={handlePhoneTypeChange}
                disabled={isLoading}
              />
            ) : (
              <>
                <RelinkDuplicateResolutionPanel activity={activity} onResolved={closeForm} />
                <CashActivityReclassification
                  activity={activity}
                  accountType={accountType}
                  onSuccess={closeForm}
                  disabled={isLoading}
                  canChangeType={canChangeType}
                />
                {/* When editing, report the type the activity is stored under. Shown
                  alongside the picker for a row that still needs one, so it is clear
                  what is being reclassified. */}
                {isEditing && (storedType ?? activity?.activityType) && (
                  <div className="flex items-center gap-2 text-sm">
                    <span className="text-muted-foreground">{t("activity:activity_type")}:</span>
                    <span className="bg-primary/10 text-primary rounded-md px-2 py-1 font-medium">
                      {storedType ?? activity?.activityType}
                    </span>
                    {canChangeType && !changingType && (
                      <Button
                        type="button"
                        variant="link"
                        size="sm"
                        className="h-auto p-0"
                        onClick={() => setChangeTypeFor(activity?.id)}
                      >
                        {t("activity:change_type")}
                      </Button>
                    )}
                    {canChangeType && changingType && (
                      <Button
                        type="button"
                        variant="link"
                        size="sm"
                        className="h-auto p-0"
                        onClick={handleCancelChangeType}
                      >
                        {t("activity:keep_type")}
                      </Button>
                    )}
                  </div>
                )}

                {/* Activity Type Picker - when creating, when editing a row whose
                  stored type has no editor of its own, and once "Change type" is
                  chosen */}
                {showPicker && (
                  <ActivityTypePicker
                    value={pickedType}
                    onSelect={handleSelectType}
                    allowedTypes={allowedTypes}
                    excludedTypes={changeTypeExcluded}
                    includeReclassificationTypes={isEditing && !storedTypeIsEditable}
                    editsOneRow={isEditing}
                  />
                )}
              </>
            )}

            {leavesLinkedTransfer && (
              <Alert>
                <Icons.AlertCircle className="h-4 w-4" />
                <AlertDescription>{t("activity:type_change_unlinks_transfer")}</AlertDescription>
              </Alert>
            )}
            {becomesTransfer && (
              <Alert>
                <Icons.AlertCircle className="h-4 w-4" />
                <AlertDescription>{t("activity:type_change_to_transfer_hint")}</AlertDescription>
              </Alert>
            )}
            {(droppedCharges.length > 0 || dropsAsset) && (
              <Alert variant="warning" data-testid="type-change-removals">
                <Icons.AlertCircle />
                <AlertDescription>
                  <ul className="space-y-0.5">
                    {droppedCharges.map((charge) => (
                      <li key={charge.kind}>
                        {t(`activity:type_change_removes_${charge.kind}`, {
                          amount: amountFormatting.formatAmount(
                            charge.amount,
                            activity?.currency ?? "",
                          ),
                        })}
                      </li>
                    ))}
                    {dropsAsset && (
                      <li>
                        {t("activity:type_change_removes_asset", {
                          asset: activity?.assetSymbol ?? activity?.assetId,
                        })}
                      </li>
                    )}
                  </ul>
                </AlertDescription>
              </Alert>
            )}

            {/* Render the appropriate form */}
            <ActivityFormRenderer
              selectedType={effectiveSelectedType}
              formIdentity={activity?.id}
              accounts={filteredAccounts}
              defaultValues={defaultValues}
              onSubmit={handleSubmit}
              onCancel={closeForm}
              isLoading={isLoading}
              isEditing={isEditing}
              originalActivity={activity}
            />

            {/* Display mutation error inside sheet */}
            {isError && (
              <Alert variant="destructive">
                <Icons.AlertCircle className="h-4 w-4" />
                <AlertTitle>{t("common:error")}</AlertTitle>
                <AlertDescription>{String(error)}</AlertDescription>
              </Alert>
            )}
          </div>

          {phoneTypeChange && (
            <SheetFooter className="shrink-0 border-t px-6 py-4 shadow-[0_-4px_6px_-1px_rgba(0,0,0,0.05)]">
              <Button
                type="button"
                className="w-full font-medium"
                disabled={isLoading}
                onClick={() => contentRef.current?.querySelector("form")?.requestSubmit()}
              >
                {isLoading ? (
                  <Spinner className="me-2 h-4 w-4" />
                ) : (
                  <Icons.Check className="me-2 h-4 w-4" />
                )}
                {t("activity:mobile_update_activity")}
              </Button>
            </SheetFooter>
          )}

          {/* Footer with Cancel button - only show when no form is selected */}
          {!effectiveSelectedType && (
            <SheetFooter>
              <Button variant="outline" onClick={closeForm}>
                {t("common:cancel")}
              </Button>
            </SheetFooter>
          )}
        </SheetContent>
      </Sheet>
      {phoneTypeChange && (
        <DiscardChangesDialog
          open={discardThen !== undefined}
          onOpenChange={(isOpen) => {
            if (!isOpen) setDiscardThen(undefined);
          }}
          onDiscard={() => discardThen?.()}
        />
      )}
    </OpenActivityFormContext>
  );
}
