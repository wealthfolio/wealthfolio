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
import type { ActivityDetails } from "@/lib/types";
import { restrictionAllowsType } from "@/lib/activity-restrictions";
import { isCashSymbol } from "@/lib/activity-utils";
import { isLiabilityAccountType } from "@/lib/constants";
import { useState, useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { ActivityTypePicker } from "./activity-type-picker";
import { ActivityFormRenderer } from "./activity-form-renderer";
import { CashActivityReclassification } from "./cash-activity-reclassification";
import type { AccountSelectOption } from "./forms/fields";
import { useActivityForm } from "../hooks/use-activity-form";
import { mapActivityTypeToPicker } from "../utils/activity-form-utils";
import { isConversionActivity } from "../utils/conversion-counterpart";
import { chargesDroppedByTypeChange, typeChangeDropsAsset } from "../utils/type-change";
import { hasActivityForm, type PickerActivityType } from "../config/activity-form-config";

const SECURITIES_TRANSFER_EXCLUDED_TYPES: readonly string[] = ["DEPOSIT", "WITHDRAWAL"];

/**
 * Types a credit card account can't hold. It takes withdrawals (charges),
 * credits, fees, interest and transfers.
 */
const CARD_EXCLUDED_TYPES: readonly string[] = [
  "DEPOSIT",
  "TAX",
  "BUY",
  "SELL",
  "DIVIDEND",
  "SPLIT",
  "ADJUSTMENT",
  "CONVERSION",
];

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
}

export function ActivityForm({
  accounts,
  transferAccounts,
  activity,
  open,
  onClose,
  hidePicker,
  allowedTypes,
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
  >(undefined);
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
  const [changeTypeFor, setChangeTypeFor] = useState<string | undefined>(undefined);
  const changingType = isEditing && changeTypeFor === activity?.id;
  // A row of a linked conversion can't change type on its own: its other leg
  // would lose its pair, so the save would be refused. It keeps the conversion form.
  const canChangeType = isEditing && storedTypeIsEditable && !isConversionActivity(activity);
  const showPicker = isEditing ? !storedTypeIsEditable || changingType : !hidePicker;
  const accountType = accounts.find(
    (account) => account.value === activity?.accountId,
  )?.accountType;
  // The picker leaves out types the save would refuse: only a cash transfer can
  // become a deposit or withdrawal, and a credit card holds none of the types
  // its account doesn't support.
  const changeTypeExcluded = changingType
    ? [
        ...(storedType === "TRANSFER" && !!activity?.assetId && !isCashSymbol(activity.assetId)
          ? SECURITIES_TRANSFER_EXCLUDED_TYPES
          : []),
        ...(isLiabilityAccountType(accountType) ? CARD_EXCLUDED_TYPES : []),
      ]
    : undefined;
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

  const handleOpenChange = useCallback(
    (isOpen: boolean) => {
      if (!isOpen) closeForm();
    },
    [closeForm],
  );

  return (
    <Sheet open={open} onOpenChange={handleOpenChange}>
      <SheetContent
        data-testid="activity-form-dialog"
        className="flex w-full flex-col overflow-hidden sm:max-w-[39.0625rem]"
      >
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

        <div className="flex-1 space-y-6 overflow-y-auto py-4">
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
  );
}
