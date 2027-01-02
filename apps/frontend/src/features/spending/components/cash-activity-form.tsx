import { getCategoryLabel } from "@/lib/taxonomy-labels";

import { isActivityEditCancelled, useActivitySplitReview } from "./activity-split-review-provider";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useForm, type Resolver } from "react-hook-form";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { zodResolver } from "@hookform/resolvers/zod";
import * as z from "zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { useEffectOnChange } from "@/hooks/use-effect-on-change";
import { createActivity, findTransferMatchCandidates, updateActivity } from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useIsMobileViewport, usePlatform } from "@/hooks/use-platform";
import { accountPickerItems } from "@/components/account-picker-items";
import { DiscardChangesDialog } from "@/components/discard-changes-dialog";
import { TypeChoice } from "@/components/type-choice";
import { useTaxonomy } from "@/hooks/use-taxonomies";
import { editableNote } from "@/lib/activity-utils";
import { ACTIVITY_SUBTYPES, ActivityStatus } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { cn, currentMinute } from "@/lib/utils";
import { invalidateSpendingCaches } from "../lib/invalidation";
import type {
  Account,
  Activity,
  ActivityCreate,
  ActivityUpdate,
  TaxonomyCategory,
} from "@/lib/types";
import { getEffectiveType } from "@/lib/types";
import { invalidTypeError, requiredError } from "@/lib/zod-errors";

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  DatePickerInput,
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  FormRowGroup,
  FormRowLabel,
  FormRowValue,
  formRowClassName,
  formRowValueClassName,
  Icons,
  MoneyInput,
  RadioGroup,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetScreen,
  SheetTitle,
  Textarea,
  Spinner,
  useAmountFormatting,
  useDateFormatting,
} from "@wealthfolio/ui";

import {
  assignActivityCategory,
  setActivityEvent,
  unassignActivityCategory,
} from "../adapters/cash-activities";
import {
  canChooseSaving,
  MANUAL_SAVING_KEY,
  getActivityTypesForAccount,
  getCashActivityLabel,
  isCreditCardAccountType,
  isCashActivityIncome,
  isCashActivityOutflow,
  isSpendingAccountType,
} from "../lib/constants";
import { createPayee, resumeActivityPayees, setActivityPayees } from "../adapters/payees";
import { useEventTypes, useSpendingEvents } from "../hooks/use-spending-events";
import { resolvePayeeId } from "../lib/payee";
import { hasPayee } from "../lib/transactions-helpers";
import type { PayeeSummary, PayeeValue } from "../types/payee";
import { useSettings } from "@/hooks/use-settings";
import { AdvancedOptionsSection } from "@/pages/activity/components/forms/fields/advanced-options-section";
import { useSpendingSettings } from "../hooks/use-spending-settings";
import { CategoryIconTile } from "./category-chips";
import { QuickCategorizePopover } from "./quick-categorize-popover";
import { QuickEventPopover } from "./quick-event-popover";
import { PayeeField } from "./payee-picker";
import type {
  ActivitySplit,
  CashActivity,
  CashFlowBucket,
  TransferLinkStatus,
} from "../types/cash-activity";
import {
  cashActivityFlowMetadata,
  describeTypeChange,
  linkableTransferType,
  resolveCashActivityChoice,
} from "../lib/cash-activity-form-utils";

const SPENDING_TAXONOMY = "spending_categories";
const INCOME_TAXONOMY = "income_sources";
const SAVINGS_TAXONOMY = "savings_categories";

function buildFormSchema(t: TFunction) {
  return z.object({
    id: z.string().optional(),
    accountId: z.string().min(1, { message: t("spending:cashForm.accountRequired") }),
    activityType: z.enum([
      "DEPOSIT",
      "WITHDRAWAL",
      "TRANSFER_IN",
      "TRANSFER_OUT",
      "FEE",
      "TAX",
      "INTEREST",
      "CREDIT",
      "REWARD",
    ]),
    activityDate: z.date({ error: requiredError(t("spending:cashForm.pickDate")) }),
    amount: z
      .number({ error: invalidTypeError(t("spending:grid.amountRequired")) })
      .min(0, { message: t("spending:cashForm.amountNonNegative") }),
    notes: z.string().optional(),
    description: z.string().optional(),
    // Advanced options. Currency defaults to the account's, so the common case
    // never sees these; a foreign charge on a domestic card needs both.
    currency: z.string().optional(),
    fxRate: z.coerce
      .number({ error: invalidTypeError(t("activity:form.err_fxrate_number")) })
      .positive({ message: t("activity:form.err_fxrate_positive") })
      .optional(),
    // Switching between a refund and a reward should never clear the other choice.
    manualSaving: z.boolean().optional(),
    categories: z.record(z.string(), z.string().optional()),
  });
}

interface FormValues {
  id?: string;
  accountId: string;
  activityType:
    | "DEPOSIT"
    | "WITHDRAWAL"
    | "TRANSFER_IN"
    | "TRANSFER_OUT"
    | "FEE"
    | "TAX"
    | "INTEREST"
    | "CREDIT"
    | "REWARD";
  activityDate: Date;
  /** Null while the field is empty, which is not the same as a 0. */
  amount: number | null;
  currency?: string;
  fxRate?: number;
  notes?: string;
  /** Undefined until loaded or typed; a save then leaves the stored one alone. */
  description?: string;
  manualSaving?: boolean;
  categories: Record<string, string | undefined>;
}

function getMobileTypeIcon(type: FormValues["activityType"]) {
  switch (type) {
    case "DEPOSIT":
      return Icons.ArrowDownLeft;
    case "WITHDRAWAL":
      return Icons.ArrowUpRight;
    case "INTEREST":
      return Icons.Percent;
    case "REWARD":
    case "CREDIT":
      return Icons.Coins;
    case "FEE":
      return Icons.DollarSign;
    case "TAX":
      return Icons.Receipt;
    case "TRANSFER_IN":
    case "TRANSFER_OUT":
      return Icons.ArrowLeftRight;
  }
}

function getMobileTypeDescription(type: FormValues["activityType"], t: TFunction) {
  switch (type) {
    case "DEPOSIT":
      return t("spending:cashForm.descDeposit");
    case "WITHDRAWAL":
      return t("spending:cashForm.descWithdrawal");
    case "INTEREST":
      return t("spending:cashForm.descInterest");
    case "REWARD":
      return t("spending:cashForm.descReward");
    case "CREDIT":
      return t("spending:cashForm.descCredit");
    case "FEE":
      return t("spending:cashForm.descFee");
    case "TAX":
      return t("spending:cashForm.descTax");
    case "TRANSFER_IN":
    case "TRANSFER_OUT":
      return t("spending:cashForm.descTransfer");
  }
}

/** What to save for the payee; "automatic" finds it again. */
type PayeeChange = PayeeValue | null | "automatic" | undefined;

interface CashActivityFormProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  activity?: Activity & {
    cashFlowBucket?: CashFlowBucket;
    assignments?: CashActivity["assignments"];
    splits?: ActivitySplit[];
    categoryAssignmentId?: string;
    categoryTaxonomyId?: string;
    categoryId?: string;
    payee?: PayeeSummary | null;
    payeeByHand?: boolean;
    suggestedPayeeName?: string | null;
    transferLinkStatus?: TransferLinkStatus | null;
  };
  /** Called when user selects Transfer in creation mode; receives the selected spending account id */
  onTransferClick?: (accountId: string) => void;
  /**
   * Called to link the saved row with the other account's side, a transfer's
   * other leg. `counterpartId` is the suggested match to select. When the
   * form saved the row first, `saved` is the row as it is now.
   */
  onLinkTransfer?: (counterpartId?: string, saved?: Activity) => void;
  /** Called after a save with what the user chose: a category, or a payee. */
  onSaved?: (
    activityId: string,
    changes: { category?: { taxonomyId: string; categoryId: string }; payee: boolean },
  ) => void;
  /** The account a new transaction starts on. */
  defaultAccountId?: string;
  /** A known creation action opens directly on its details. */
  intent?: "expense" | "income";
}

export function CashActivityForm({
  open,
  onOpenChange,
  activity,
  onTransferClick,
  onLinkTransfer,
  onSaved,
  defaultAccountId,
  intent,
}: CashActivityFormProps) {
  const { t } = useTranslation();
  const pickerId = useId();
  const reviewEdits = useActivitySplitReview();
  const formSchema = useMemo(() => buildFormSchema(t), [t]);
  const isEditing = !!activity?.id;
  // The type the row shows: a synced row keeps its source type and stores the
  // user's choice as an override, which is the one to edit and compare with.
  const savedType = activity
    ? (getEffectiveType(activity) as FormValues["activityType"])
    : undefined;
  const savedChoice =
    savedType === "CREDIT" && activity?.subtype === ACTIVITY_SUBTYPES.BONUS ? "REWARD" : savedType;
  const isQuickEntry = !isEditing && !!intent;
  const initialType = intent === "income" ? "DEPOSIT" : "WITHDRAWAL";
  const isMobile = useIsMobileViewport();
  const [currentStep, setCurrentStep] = useState<1 | 2>(isEditing || isQuickEntry ? 2 : 1);
  const qc = useQueryClient();
  const { accounts } = useAccounts({ filterActive: false });
  const { settings } = useSpendingSettings();
  const { data: appSettings } = useSettings();
  const baseCurrency = appSettings?.baseCurrency;
  const trackedAccountIds = settings?.accountIds;
  const presetAccountId = activity?.accountId ?? defaultAccountId;
  const spendingAccounts = useMemo(() => {
    const tracked = new Set(trackedAccountIds ?? []);
    return (accounts ?? []).filter(
      (a: Account) =>
        isSpendingAccountType(a.accountType) &&
        (tracked.has(a.id) || a.id === presetAccountId) &&
        (a.isActive || a.id === presetAccountId) &&
        (!isQuickEntry || intent !== "income" || !isCreditCardAccountType(a.accountType)),
    );
  }, [accounts, presetAccountId, trackedAccountIds, isQuickEntry, intent]);

  const accountItems = useMemo(
    () =>
      spendingAccounts.map((acc) => ({ value: acc.id, label: `${acc.name} (${acc.currency})` })),
    [spendingAccounts],
  );
  // The phone screen lists each account with its type icon and currency, under its
  // group when the accounts span more than one. Keyed on the label string, not `t`,
  // so the items keep their identity across renders.
  const uncategorizedLabel = t("dashboard:uncategorized");
  const accountScreenItems = useMemo(
    () => accountPickerItems(spendingAccounts, uncategorizedLabel),
    [spendingAccounts, uncategorizedLabel],
  );

  // Used only to look up the selected category's name/color for the trigger label.
  // QuickCategorizePopover loads its own data internally.
  const spending = useTaxonomy(SPENDING_TAXONOMY);
  const income = useTaxonomy(INCOME_TAXONOMY);
  const savings = useTaxonomy(SAVINGS_TAXONOMY);

  const allCategoriesById = useMemo(() => {
    const map = new Map<string, TaxonomyCategory>();
    [
      ...(spending.data?.categories ?? []),
      ...(income.data?.categories ?? []),
      ...(savings.data?.categories ?? []),
    ].forEach((c) => map.set(c.id, c));
    return map;
  }, [spending.data?.categories, income.data?.categories, savings.data?.categories]);

  // Event lookup for the trigger label. Errors surface only via the
  // QuickEventPopover the user opens to pick an event (handled there);
  // the label render gracefully falls back to "Tag event" when events
  // can't load, so no inline error is needed in the form chrome.
  const { data: events = [] } = useSpendingEvents();
  const { data: eventTypes = [] } = useEventTypes();
  const eventsById = useMemo(() => new Map(events.map((e) => [e.id, e])), [events]);
  const eventTypeById = useMemo(() => new Map(eventTypes.map((t) => [t.id, t])), [eventTypes]);

  // Event id stored separately (not part of the form schema since it's persisted
  // via setActivityEvent rather than the activity create/update payload).
  const [eventId, setEventId] = useState<string | null>(activity?.eventId ?? null);
  // The event may already be saved when a later payee edit fails.
  const savedEventId = useRef(eventId);
  // The payee is saved apart too. Undefined leaves it as it is, so a save of
  // anything else never turns an automatic payee into one set by hand.
  const [payeeChange, setPayeeChange] = useState<PayeeChange>();
  const [moreOptionsOpen, setMoreOptionsOpen] = useState(false);
  const [amountFocused, setAmountFocused] = useState(false);
  // iOS shows no caret for a field focused without a tap, so while the amount has
  // focus but has not been tapped, a drawn caret stands in for it.
  const [amountTapped, setAmountTapped] = useState(false);
  const amountInputRef = useRef<HTMLInputElement>(null);
  const { isIOS } = usePlatform();
  const [confirmDiscard, setConfirmDiscard] = useState(false);

  // Empty for a new entry, and for a draft an import or sync got no amount for.
  const initialAmount = activity?.amount != null ? Math.abs(parseFloat(activity.amount)) : null;
  // Switching back to a bucket restores its existing category.
  const initialCategories = Object.fromEntries(
    (activity?.assignments ?? []).map(({ taxonomyId, categoryId }) => [taxonomyId, categoryId]),
  );
  if (activity?.categoryTaxonomyId && activity.categoryId) {
    initialCategories[activity.categoryTaxonomyId] = activity.categoryId;
  }
  // A category can already be saved when a later edit step fails.
  const savedCategories = useRef(initialCategories);
  const form = useForm<FormValues>({
    resolver: zodResolver(formSchema) as Resolver<FormValues>,
    defaultValues: {
      accountId: presetAccountId ?? "",
      activityType: savedChoice ?? initialType,
      activityDate: activity?.activityDate ? new Date(activity.activityDate) : currentMinute(),
      amount: initialAmount,
      currency: activity?.currency ?? "",
      fxRate: activity?.fxRate != null ? Number(activity.fxRate) : undefined,
      notes: editableNote(activity?.notes, activity) ?? "",
      description: activity?.description ?? undefined,
      categories: initialCategories,
    },
  });

  useEffectOnChange(() => {
    if (open) {
      savedCategories.current = initialCategories;
      form.reset({
        accountId:
          presetAccountId ??
          (isQuickEntry && spendingAccounts.length !== 1 ? "" : (spendingAccounts[0]?.id ?? "")),
        activityType: savedChoice ?? initialType,
        activityDate: activity?.activityDate ? new Date(activity.activityDate) : currentMinute(),
        amount: initialAmount,
        // Seeded from the activity, not the account: recomputing it on save is
        // what would silently turn a 9.59 USD charge into 9.59 CAD.
        currency: activity?.currency ?? "",
        fxRate: activity?.fxRate != null ? Number(activity.fxRate) : undefined,
        notes: editableNote(activity?.notes, activity) ?? "",
        description: activity?.description ?? undefined,
        categories: initialCategories,
      });
      savedEventId.current = activity?.eventId ?? null;
      setEventId(savedEventId.current);
      setPayeeChange(undefined);
      setCurrentStep(activity?.id || isQuickEntry ? 2 : 1);
      // A new session starts on the form, with the amount's placeholder showing.
      setMoreOptionsOpen(false);
      setConfirmDiscard(false);
      setAmountTapped(false);
    }
  }, [open, activity, savedChoice, spendingAccounts, form, initialType, isQuickEntry]);

  const choice = form.watch("activityType");
  const watchAccountId = form.watch("accountId");
  const selectedAccount = spendingAccounts.find((a) => a.id === watchAccountId);
  const isCreditCardAccount = isCreditCardAccountType(selectedAccount?.accountType);
  const { activityType: watchType, subtype: watchSubtype } = resolveCashActivityChoice({
    activityType: choice,
    accountType: selectedAccount?.accountType,
    existingActivityType: savedType,
    existingSubtype: activity?.subtype,
  });
  const needsReview = isEditing && !!activity?.needsReview;
  const clearsReview = needsReview && activity?.status !== ActivityStatus.DRAFT;
  // Amounts are stored without a sign; the type says which way the money goes,
  // so the field shows that sign and colour, as the list does, and says it in
  // words for anyone who cannot tell the colours apart.
  const amountIsOutflow = isCashActivityOutflow(watchType, selectedAccount?.accountType);
  const amountSign = watchType ? (amountIsOutflow ? "\u2212" : "+") : undefined;
  const amountColor = watchType
    ? amountIsOutflow
      ? "text-foreground"
      : "text-success"
    : undefined;
  const amountDirection =
    watchType && selectedAccount
      ? t(
          isCreditCardAccount
            ? amountIsOutflow
              ? "spending:cashForm.direction.cardOwesMore"
              : "spending:cashForm.direction.cardOwesLess"
            : amountIsOutflow
              ? "spending:cashForm.direction.paidFrom"
              : "spending:cashForm.direction.receivedIn",
          { account: selectedAccount.name },
        )
      : null;
  const transferActionLabel = isCreditCardAccount
    ? t("spending:cashForm.recordPayment")
    : t("spending:cashForm.transferBetween");
  const activityTypeOptions = useMemo<FormValues["activityType"][]>(() => {
    const options: FormValues["activityType"][] = [
      ...getActivityTypesForAccount(selectedAccount?.accountType),
    ];
    options.splice(options.indexOf("CREDIT") + 1, 0, "REWARD");
    const currentType = savedType;
    const all = currentType && !options.includes(currentType) ? [...options, currentType] : options;
    // A saved row can become a transfer, or stop being one. A new transfer has
    // two sides, so it is entered with the transfer action instead.
    return isEditing ? all : all.filter((t) => t !== "TRANSFER_IN" && t !== "TRANSFER_OUT");
  }, [savedType, isEditing, selectedAccount?.accountType]);
  const mobileTypeOptions = useMemo(
    () =>
      activityTypeOptions.map((type) => {
        const { activityType, subtype } = resolveCashActivityChoice({
          activityType: type,
          accountType: selectedAccount?.accountType,
          existingActivityType: savedType,
          existingSubtype: activity?.subtype,
        });
        return {
          type,
          label: getCashActivityLabel(t, activityType, selectedAccount?.accountType, subtype),
          description: getMobileTypeDescription(type, t),
          Icon: getMobileTypeIcon(type),
        };
      }),
    [activityTypeOptions, selectedAccount?.accountType, savedType, activity?.subtype, t],
  );
  const isIncomeType = isCashActivityIncome(watchType, selectedAccount?.accountType, watchSubtype);
  // Only the saved classification can use the server's original bucket.
  const savedBucket =
    choice === savedChoice && watchAccountId === activity?.accountId
      ? activity?.cashFlowBucket
      : undefined;
  const amount = form.watch("amount");
  const savingEligible =
    !!activity &&
    canChooseSaving(
      {
        ...activity,
        activityType: watchType,
        activityTypeOverride: undefined,
        amount: String(amount ?? 0),
      },
      selectedAccount?.accountType,
    );
  const savedManualSaving = activity?.metadata?.[MANUAL_SAVING_KEY] === true;
  const manualSaving = form.watch("manualSaving") ?? savedManualSaving;
  const cashFlowBucket = savingEligible ? (manualSaving ? "saving" : "spending") : savedBucket;
  const isNeutralBucket = cashFlowBucket === "neutral";
  const categoryScope =
    cashFlowBucket === "saving" ? "saving" : isIncomeType ? "income" : "expense";
  const categoryTaxonomy =
    categoryScope === "saving"
      ? SAVINGS_TAXONOMY
      : isIncomeType
        ? INCOME_TAXONOMY
        : SPENDING_TAXONOMY;
  const categoryLabel =
    cashFlowBucket === "saving"
      ? t("spending:cashForm.savingsCategory")
      : isIncomeType
        ? t("spending:cashForm.incomeSource")
        : t("spending:cashForm.spendingCategory");
  // A phone row shares its width with the choice, so plain spending says "Category".
  const categoryRowLabel =
    isMobile && cashFlowBucket !== "saving" && !isIncomeType
      ? t("spending:filters.category")
      : categoryLabel;

  useEffect(() => {
    if (!selectedAccount) return;
    if (!activityTypeOptions.includes(choice)) {
      form.setValue("activityType", activityTypeOptions[0]);
    }
  }, [activityTypeOptions, choice, form, selectedAccount]);

  const saveMutation = useMutation({
    mutationFn: async (values: FormValues) => {
      const dateStr = values.activityDate.toISOString();
      const account = spendingAccounts.find((a) => a.id === values.accountId);
      // The account's currency is only the default. Taking it unconditionally
      // rewrote an existing activity's currency on every save, turning a 9.59
      // USD charge on a CAD card into 9.59 CAD without changing the number.
      const currency = values.currency?.trim() || account?.currency || "USD";
      // A rate converts `currency` into the ACCOUNT's currency, so it holds only
      // while both ends are the pair it was entered against. Moving the activity
      // to a differently-denominated account leaves a seeded rate describing a
      // pair that no longer exists, and the field is collapsed by default — so a
      // USD->CAD rate would be reread as USD->EUR rather than questioned. A rate
      // the user typed themselves is theirs to keep.
      const seededRate = activity?.fxRate != null ? Number(activity.fxRate) : undefined;
      const seededAgainst = activity
        ? spendingAccounts.find((a) => a.id === activity.accountId)?.currency
        : undefined;
      const rateHolds =
        values.fxRate !== seededRate ||
        (activity?.currency === currency && seededAgainst === account?.currency);
      // Only meaningful when the money moved in something other than the
      // account's own currency; otherwise the rate is 1 and worth nothing.
      const fxRate = currency !== account?.currency && rateHolds ? (values.fxRate ?? null) : null;
      const { activityType, subtype } = resolveCashActivityChoice({
        activityType: values.activityType,
        accountType: account?.accountType,
        existingActivityType: savedType,
        existingSubtype: activity?.subtype,
      });

      let saved: Activity;
      if (isEditing && activity?.id) {
        const metadata = cashActivityFlowMetadata(
          activityType,
          subtype,
          activity.metadata,
          savedType,
        );
        const update: ActivityUpdate = {
          id: activity.id,
          accountId: values.accountId,
          activityType,
          subtype,
          activityDate: dateStr,
          // Keep an unchanged amount at its original precision.
          amount:
            (activityType === "CREDIT" || savingEligible) && values.amount === initialAmount
              ? activity.amount
              : values.amount,
          currency,
          fxRate,
          comment: values.notes ?? null,
          description: values.description,
          metadata:
            savingEligible && values.manualSaving !== undefined
              ? { ...metadata, [MANUAL_SAVING_KEY]: values.manualSaving }
              : metadata,
          // Saving the form is a review, as on the Investments form: every
          // field was on screen. A draft stays in review until it is approved.
          ...(clearsReview ? { needsReview: false } : {}),
        };
        const [reviewed] = await reviewEdits([update]);
        saved = await updateActivity(reviewed);
      } else {
        const create: ActivityCreate = {
          accountId: values.accountId,
          activityType,
          subtype,
          activityDate: dateStr,
          amount: values.amount,
          currency,
          fxRate,
          comment: values.notes ?? null,
          description: values.description,
          metadata: cashActivityFlowMetadata(activityType, subtype),
        };
        saved = await createActivity(create);
      }

      // Keep assignments from other buckets intact. Only the matching one is visible.
      const oldCategory = initialCategories[categoryTaxonomy] ?? "";
      const savedCategory = savedCategories.current[categoryTaxonomy] ?? "";
      const newCategory = showNeutralCategory
        ? savedCategory
        : (values.categories[categoryTaxonomy] ?? "");
      let categorySaved = true;
      if (newCategory !== savedCategory) {
        if (newCategory) {
          try {
            // Assignment upserts the selected taxonomy. Keep the old category if it fails.
            await assignActivityCategory(saved.id, categoryTaxonomy, newCategory);
          } catch (error) {
            if (isEditing) throw error;
            // The credit already exists. Retrying creation would duplicate it.
            categorySaved = false;
            toast.error(t("spending:cashForm.categoryNotSaved"));
          }
        } else {
          await unassignActivityCategory(saved.id, categoryTaxonomy);
        }
        if (categorySaved) {
          savedCategories.current = { ...savedCategories.current, [categoryTaxonomy]: newCategory };
        }
      }

      let eventSaved = true;
      if (eventId !== savedEventId.current) {
        try {
          await setActivityEvent(saved.id, eventId);
          savedEventId.current = eventId;
        } catch (error) {
          // An edit can retry in place. A new transaction is already saved.
          if (isEditing) throw error;
          eventSaved = false;
        }
      }

      // After the activity, so an automatic payee is found by its new text.
      let payeeSet = false;
      if (payeeChange === "automatic") {
        await resumeActivityPayees([saved.id]);
      } else if (payeeChange !== undefined) {
        try {
          const payeeId = await resolvePayeeId(payeeChange, (name) => createPayee({ name }));
          // A category the user chose or cleared here stays as they left it.
          await setActivityPayees([saved.id], payeeId, newCategory === oldCategory);
          payeeSet = !!payeeId;
        } catch (error) {
          // A new activity is saved by now, and saving again would create it
          // twice. Its payee can be set where it is listed.
          if (isEditing) throw error;
          toast.error(t("spending:payees.setFailed"));
        }
      }

      const category =
        categorySaved && newCategory && newCategory !== oldCategory
          ? { taxonomyId: categoryTaxonomy, categoryId: newCategory }
          : undefined;
      return { saved, payeeSet, category, eventSaved };
    },
    onSuccess: ({ saved, payeeSet, category, eventSaved }) => {
      invalidateSpendingCaches(qc);
      qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
      qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      onSaved?.(saved.id, { category, payee: payeeSet });
      const message = isEditing
        ? t("spending:cashForm.activityUpdated")
        : intent === "expense"
          ? t("spending:cashForm.expenseAdded")
          : intent === "income"
            ? t("spending:cashForm.incomeAdded")
            : t("spending:cashForm.activityCreated");
      if (eventSaved) {
        toast.success(message);
      } else {
        toast.warning(message, { description: t("common:notifications.failed_to_set_event") });
      }
      onOpenChange(false);
    },
    onError: (e: unknown) => {
      if (isActivityEditCancelled(e)) return;
      toast.error(t("spending:cashForm.saveFailed", { message: (e as Error).message ?? e }));
    },
  });

  const isMobileCreate = isMobile && !isEditing;
  const showChoiceFields = isQuickEntry || !isMobileCreate || currentStep === 1;
  const showDetailsFields = isQuickEntry || !isMobileCreate || currentStep === 2;
  const focusAmountOnShow = open && isMobileCreate && (isQuickEntry || currentStep === 2);

  // A new entry on a phone opens on the amount with its caret showing. Moving on
  // from the type step removes the focused Next button; focusing the amount in the
  // same commit keeps the sheet from moving focus to itself.
  useLayoutEffect(() => {
    if (focusAmountOnShow) amountInputRef.current?.focus({ preventScroll: true });
  }, [focusAmountOnShow]);

  const handleMobileNext = async () => {
    const isValid = await form.trigger(["accountId", "activityType"]);
    if (isValid) setCurrentStep(2);
  };

  // Read during render so the form tracks them for the close check below.
  // A successful save closes the sheet itself; a failed one leaves the input to protect.
  const { dirtyFields } = form.formState;
  const handleSheetOpenChange = (
    next: boolean,
    details?: { reason: string; cancel: () => void },
  ) => {
    // Escape (Android's Back) on a phone's details step goes back to the type
    // step, as the footer's Back does, instead of closing the sheet.
    const onDetailsStep =
      isMobile && currentStep > 1 && !isEditing && !isQuickEntry && !saveMutation.isPending;
    if (!next && details?.reason === "escape-key" && onDetailsStep) {
      details.cancel();
      setCurrentStep(1);
      return;
    }
    // Typed input is kept unless the user says to drop it. Picking the type of a new
    // entry is not input; changing an existing one's type, or its event, is.
    const hasUnsavedInput =
      Object.keys(dirtyFields).some((field) => isEditing || field !== "activityType") ||
      eventId !== savedEventId.current ||
      payeeChange !== undefined;
    if (!next && hasUnsavedInput) {
      setConfirmDiscard(true);
      return;
    }
    onOpenChange(next);
  };

  const handleTransferAction = async () => {
    if (!onTransferClick) return;
    const isValid = await form.trigger("accountId");
    if (!isValid || !watchAccountId) return;
    onOpenChange(false);
    onTransferClick(watchAccountId);
  };

  // Category and event match the account select. On phones each opens a screen
  // of the sheet, which the forward chevron says.
  const pickerTriggerClassName = "w-full justify-between";
  const pickerChevron = isMobile ? (
    <Icons.ChevronRight
      className="ms-2 h-4 w-4 shrink-0 opacity-50 rtl:rotate-180"
      aria-hidden="true"
    />
  ) : (
    <Icons.ChevronDown className="ms-2 h-4 w-4 shrink-0 opacity-50" aria-hidden="true" />
  );

  const amountField = (
    <FormField
      control={form.control}
      name="amount"
      render={({ field }) => (
        <FormItem>
          <FormLabel>{t("common:amount")}</FormLabel>
          <FormControl>
            <MoneyInput
              value={field.value}
              prefix={amountSign}
              className={amountColor}
              onValueChange={(v: number | undefined) => field.onChange(v ?? null)}
            />
          </FormControl>
          {amountDirection && <FormDescription>{amountDirection}</FormDescription>}
          <FormMessage />
        </FormItem>
      )}
    />
  );

  // Each field once; desktop stacks them as labelled fields, phones as rows.
  const accountField = (
    <FormField
      control={form.control}
      name="accountId"
      render={({ field }) => (
        <FormItem className={cn(isMobile && "gap-0")}>
          <FormLabel className={cn(isMobile && "sr-only")}>{t("common:account")}</FormLabel>
          <Select
            items={isMobile ? accountScreenItems : accountItems}
            onValueChange={field.onChange}
            value={field.value}
          >
            <FormControl>
              <SelectTrigger className={cn(isMobile && formRowClassName)}>
                {isMobile && <FormRowLabel>{t("common:account")}</FormRowLabel>}
                <SelectValue
                  className={cn(isMobile && formRowValueClassName)}
                  placeholder={t("spending:cashForm.selectAccount")}
                />
              </SelectTrigger>
            </FormControl>
            <SelectContent>
              {spendingAccounts.map((acc) => (
                <SelectItem key={acc.id} value={acc.id}>
                  {acc.name} ({acc.currency})
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <FormMessage className={cn(isMobile && "px-4 pb-2")} />
        </FormItem>
      )}
    />
  );

  const typeGridField = (
    <FormField
      control={form.control}
      name="activityType"
      render={({ field }) => (
        <FormItem>
          <FormLabel id={`${pickerId}-title`} className="text-lg leading-none font-semibold">
            {t("spending:cashForm.selectType")}
          </FormLabel>
          <FormControl>
            <RadioGroup
              aria-labelledby={`${pickerId}-title`}
              className="grid-cols-2 gap-2 pb-1"
              onValueChange={field.onChange}
              value={field.value}
            >
              {mobileTypeOptions.map(({ type, label, description, Icon }) => (
                <TypeChoice
                  key={type}
                  id={`${pickerId}-${type}`}
                  value={type}
                  label={label}
                  description={description}
                  icon={Icon}
                  selected={field.value === type}
                />
              ))}
            </RadioGroup>
          </FormControl>
          <FormMessage />
        </FormItem>
      )}
    />
  );

  const typeSelectField = (
    <FormField
      control={form.control}
      name="activityType"
      render={({ field }) => (
        <FormItem className={cn(isMobile && "gap-0")}>
          <FormLabel className={cn(isMobile && "sr-only")}>{t("common:type")}</FormLabel>
          <Select
            items={mobileTypeOptions.map(({ type, label }) => ({
              value: type,
              label,
            }))}
            onValueChange={field.onChange}
            value={field.value}
          >
            <FormControl>
              <SelectTrigger className={cn(isMobile && formRowClassName)}>
                {isMobile && <FormRowLabel>{t("common:type")}</FormRowLabel>}
                <SelectValue className={cn(isMobile && formRowValueClassName)} />
              </SelectTrigger>
            </FormControl>
            <SelectContent>
              {mobileTypeOptions.map(({ type, label }) => (
                <SelectItem key={type} value={type}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <FormMessage />
        </FormItem>
      )}
    />
  );

  const transferButtonField =
    !isEditing && onTransferClick ? (
      <FormItem>
        <FormLabel>
          {isCreditCardAccount ? t("spending:cashForm.payment") : t("spending:cashForm.transfer")}
        </FormLabel>
        <Button
          type="button"
          variant="outline"
          className="w-full justify-start gap-2"
          disabled={!watchAccountId}
          onClick={handleTransferAction}
        >
          <Icons.ArrowLeftRight className="h-4 w-4" />
          {transferActionLabel}
        </Button>
      </FormItem>
    ) : null;

  // Changing a saved row's type says how reports will count it, before saving.
  const typeChange =
    isEditing && activity
      ? describeTypeChange(
          { activityType: savedType ?? activity.activityType, subtype: activity.subtype },
          { activityType: watchType, subtype: watchSubtype },
          selectedAccount?.accountType,
        )
      : null;
  // A card's payment and advance notes already say which way the balance goes.
  const balanceNote = !isCreditCardAccount
    ? t("spending:cashForm.typeChange.reversesBalance")
    : typeChange?.effect === "cardPayment" || typeChange?.effect === "cardAdvance"
      ? null
      : isCashActivityOutflow(watchType, selectedAccount?.accountType)
        ? t("spending:cashForm.typeChange.owesMore")
        : t("spending:cashForm.typeChange.owesLess");
  const reviewNotice = needsReview ? (
    <Alert variant="warning" role="status">
      <Icons.AlertTriangle aria-hidden="true" />
      <AlertTitle>{t("spending:cashForm.review.title")}</AlertTitle>
      <AlertDescription>
        {clearsReview
          ? t("spending:cashForm.review.saveClears")
          : t("spending:cashForm.review.draft")}
      </AlertDescription>
    </Alert>
  ) : null;
  const typeChangeNotice =
    typeChange && (cashFlowBucket !== "saving" || typeChange.reversesBalance) ? (
      <Alert>
        <Icons.Info className="h-4 w-4" aria-hidden="true" />
        <AlertDescription>
          {[
            cashFlowBucket !== "saving" &&
              typeChange.effect &&
              t(`spending:cashForm.typeChange.${typeChange.effect}`),
            typeChange.reversesBalance && balanceNote,
          ]
            .filter(Boolean)
            .join(" ")}
        </AlertDescription>
      </Alert>
    ) : null;

  // A transfer's other side: the account the money came from or went to. A
  // saved row links as the transfer it would become. When the chosen transfer
  // is a different one, such as a card advance made a payment, the row saves
  // the change first and then links. The account must be unchanged.
  const isTransferChoice = watchType === "TRANSFER_IN" || watchType === "TRANSFER_OUT";
  // A card's transfer has no category, nor has a neutral row until its type
  // changes. A bank's one-sided transfer still counts under its category.
  const showNeutralCategory =
    (isTransferChoice && isCreditCardAccount) || (isNeutralBucket && watchType === savedType);
  const canLink =
    isEditing &&
    !!activity?.id &&
    !!onLinkTransfer &&
    isTransferChoice &&
    watchAccountId === activity.accountId &&
    !!savedType;
  const linkSavesFirst =
    canLink && linkableTransferType(savedType, selectedAccount?.accountType) !== watchType;
  const { data: savedSuggestion } = useQuery({
    queryKey: ["transfer-match-suggestion", activity?.id, savedType],
    queryFn: async () => {
      const [first] = await findTransferMatchCandidates({
        activityId: activity!.id,
        windowDays: 7,
        limit: 1,
        includeCashFlows: true,
      });
      return first ?? null;
    },
    enabled: open && canLink && !linkSavesFirst,
    staleTime: 30_000,
  });
  const formatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  // The query keeps its last answer once disabled: a match found for the
  // saved row's own transfer doesn't fit a different one chosen since.
  const suggestedMatch = linkSavesFirst ? null : savedSuggestion;
  const suggestedAccount = suggestedMatch
    ? accounts?.find((account) => account.id === suggestedMatch.activity.accountId)
    : undefined;
  const linkRowLabel =
    watchType === "TRANSFER_OUT"
      ? t("spending:cashForm.linkRow.sentTo")
      : isCreditCardAccount
        ? t("spending:cashForm.linkRow.paidFrom")
        : t("spending:cashForm.linkRow.receivedFrom");
  // Leaving for the link sheet drops what was typed here, so it asks first.
  const [pendingLink, setPendingLink] = useState<{ counterpartId?: string } | null>(null);
  const startLink = (counterpartId?: string) => {
    if (linkSavesFirst) {
      void form.handleSubmit(async (values) => {
        const result = await saveMutation.mutateAsync(values).catch(() => null);
        if (result) onLinkTransfer?.(undefined, result.saved);
      })();
      return;
    }
    const hasOtherInput =
      Object.keys(dirtyFields).some((field) => field !== "activityType") ||
      eventId !== savedEventId.current ||
      payeeChange !== undefined;
    if (hasOtherInput) {
      setPendingLink({ counterpartId });
      return;
    }
    onOpenChange(false);
    onLinkTransfer?.(counterpartId);
  };
  const linkField = canLink ? (
    <FormItem className={cn(isMobile && "gap-0")}>
      <FormLabel className={cn(isMobile && "sr-only")}>{linkRowLabel}</FormLabel>
      <Button
        type="button"
        variant="field"
        className={isMobile ? formRowClassName : pickerTriggerClassName}
        onClick={() => startLink()}
        disabled={saveMutation.isPending}
      >
        {isMobile && <FormRowLabel>{linkRowLabel}</FormRowLabel>}
        <span className={cn("text-muted-foreground truncate", isMobile && "ms-auto")}>
          {t("spending:cashForm.linkRow.untracked")}
        </span>
        {pickerChevron}
      </Button>
      {suggestedMatch && suggestedAccount ? (
        <div
          className={cn(
            "text-muted-foreground flex items-center justify-between gap-2 text-sm",
            isMobile && "px-4 py-2",
          )}
        >
          <span className="min-w-0 truncate">
            {t("spending:cashForm.linkRow.suggested", {
              account: suggestedAccount.name,
              date: dateFormatting.formatDate(suggestedMatch.activity.activityDate),
              amount: formatting.formatAmount(
                Math.abs(Number(suggestedMatch.activity.amount ?? 0)),
                suggestedMatch.activity.currency,
              ),
            })}
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="shrink-0"
            onClick={() => startLink(suggestedMatch.activity.id)}
            disabled={saveMutation.isPending}
          >
            <Icons.Link className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
            {t("spending:cashForm.linkRow.link")}
          </Button>
        </div>
      ) : null}
      {!isMobile && (
        <p className="text-muted-foreground text-xs">
          {linkSavesFirst
            ? t("spending:cashForm.linkRow.savesFirst")
            : t("spending:cashForm.linkRow.hint")}
        </p>
      )}
    </FormItem>
  ) : null;

  const transferCard = onTransferClick ? (
    <button
      type="button"
      className={cn(
        "flex w-full items-start gap-3 rounded-lg border p-4 text-start transition-all",
        "hover:bg-muted/50 active:scale-[0.98]",
        "disabled:cursor-not-allowed disabled:opacity-50",
      )}
      disabled={!watchAccountId}
      onClick={handleTransferAction}
    >
      <div className="mt-0.5 flex-shrink-0">
        <div className="bg-muted flex h-10 w-10 items-center justify-center rounded-full transition-colors">
          <Icons.ArrowLeftRight className="text-muted-foreground h-5 w-5" />
        </div>
      </div>
      <div className="min-w-0 flex-1">
        <div className="text-foreground font-medium">{transferActionLabel}</div>
        <div className="text-muted-foreground mt-1 text-sm">
          {isCreditCardAccount
            ? t("spending:cashForm.payCardDesc")
            : t("spending:cashForm.descTransfer")}
        </div>
      </div>
    </button>
  ) : null;

  const dateField = (
    <FormField
      control={form.control}
      name="activityDate"
      render={({ field }) => (
        <FormItem
          className={cn(
            "flex flex-col",
            isMobile && "min-h-14 flex-row flex-wrap items-center gap-x-3 gap-y-0 px-4",
          )}
        >
          <FormLabel className={cn(isMobile && "shrink-0 text-base font-normal")}>
            {t("common:date")}
          </FormLabel>
          <DatePickerInput
            value={field.value}
            onChange={(d?: Date) => field.onChange(d)}
            disabled={field.disabled}
            enableTime
            appearance={isMobile ? "row" : "field"}
            className={cn(isMobile && "ms-auto min-w-0")}
          />
          <FormMessage />
        </FormItem>
      )}
    />
  );

  const categoryField = (
    <FormField
      control={form.control}
      name={`categories.${categoryTaxonomy}`}
      render={({ field }) => {
        const currentCatId = field.value;
        const currentCat = currentCatId ? allCategoriesById.get(currentCatId) : null;
        const currentParent = currentCat?.parentId
          ? allCategoriesById.get(currentCat.parentId)
          : null;
        const currentCatLabel = currentCat
          ? getCategoryLabel(t, currentCat.taxonomyId, currentCat.id, currentCat.name)
          : "";
        const currentParentLabel = currentParent
          ? getCategoryLabel(t, currentParent.taxonomyId, currentParent.id, currentParent.name)
          : "";
        const neutralLabel =
          watchType === "TRANSFER_IN" || watchType === "TRANSFER_OUT"
            ? t("spending:cashForm.neutralTransfer")
            : t("spending:transactions.neutral");
        return (
          <FormItem className={cn(isMobile && "gap-0")}>
            {" "}
            <FormLabel className={cn(isMobile && "sr-only")}>
              {showNeutralCategory ? t("spending:filters.category") : categoryLabel}
            </FormLabel>
            {(activity?.splits?.length ?? 0) > 0 ? (
              <p
                className={cn(
                  "text-muted-foreground rounded-md border px-3 py-2 text-sm",
                  isMobile && "rounded-none border-0 px-4 py-3",
                )}
              >
                {t("spending:split.categoryProtected")}
              </p>
            ) : showNeutralCategory ? (
              <div
                className={cn(
                  "border-input bg-muted/40 text-muted-foreground h-input-height flex items-center rounded-md border px-3 py-2 text-sm",
                  isMobile && formRowClassName,
                )}
              >
                {isMobile && <FormRowLabel>{t("spending:filters.category")}</FormRowLabel>}
                {/* On a phone the value sits at the row's end, like the other rows'. */}
                {isMobile ? <FormRowValue>{neutralLabel}</FormRowValue> : neutralLabel}
              </div>
            ) : (
              <QuickCategorizePopover
                title={categoryRowLabel}
                scope={categoryScope}
                onSavingChange={
                  savingEligible
                    ? (id) => {
                        form.setValue("manualSaving", id !== null, { shouldDirty: true });
                        if (id)
                          form.setValue(`categories.${SAVINGS_TAXONOMY}`, id, {
                            shouldDirty: true,
                          });
                      }
                    : undefined
                }
                selectedCategoryId={currentCatId ?? null}
                onSelect={(_, catId) => field.onChange(catId)}
                onClear={() => field.onChange("")}
                trigger={
                  <FormControl>
                    <Button
                      type="button"
                      variant="field"
                      className={isMobile ? formRowClassName : pickerTriggerClassName}
                      aria-label={
                        currentCat
                          ? t("spending:transactions.changeCategory", {
                              name: currentCatLabel,
                            })
                          : t("spending:cashForm.pickCategory")
                      }
                    >
                      {isMobile && <FormRowLabel>{categoryRowLabel}</FormRowLabel>}
                      {currentCat ? (
                        <span
                          className={cn(
                            "flex min-w-0 items-center gap-2",
                            isMobile && "text-muted-foreground ms-auto",
                          )}
                        >
                          <CategoryIconTile
                            icon={currentCat.icon ?? null}
                            color={currentCat.color ?? null}
                            className="h-5 w-5"
                            iconClassName="h-3 w-3"
                          />
                          <span className="truncate">
                            {/* A phone row has room for the choice alone, not its path. */}
                            {currentParent && !isMobile ? `${currentParentLabel} / ` : ""}
                            {currentCatLabel}
                          </span>
                        </span>
                      ) : (
                        <span className={cn("text-muted-foreground", isMobile && "ms-auto")}>
                          {isMobile
                            ? t("spending:cashForm.none")
                            : t("spending:cashForm.pickCategoryOptional")}
                        </span>
                      )}
                      {pickerChevron}
                    </Button>
                  </FormControl>
                }
              />
            )}
            <FormMessage />
          </FormItem>
        );
      }}
    />
  );

  const eventField = (
    <FormItem className={cn(isMobile && "gap-0")}>
      {" "}
      <FormLabel className={cn(isMobile && "sr-only")}>{t("spending:filters.event")}</FormLabel>
      <QuickEventPopover
        title={t("spending:filters.event")}
        selectedEventId={eventId}
        onSelect={setEventId}
        onClear={() => setEventId(null)}
        defaultDate={form.watch("activityDate") ?? undefined}
        trigger={
          <Button
            type="button"
            variant="field"
            className={isMobile ? formRowClassName : pickerTriggerClassName}
            aria-label={
              eventId && eventsById.get(eventId)
                ? t("spending:transactions.changeEvent", {
                    name: eventsById.get(eventId)?.name,
                  })
                : t("spending:cashForm.tagAnEvent")
            }
          >
            {isMobile && <FormRowLabel>{t("spending:filters.event")}</FormRowLabel>}
            {(() => {
              const ev = eventId ? eventsById.get(eventId) : null;
              if (!ev) {
                return (
                  <span className={cn("text-muted-foreground", isMobile && "ms-auto")}>
                    {isMobile
                      ? t("spending:cashForm.none")
                      : t("spending:cashForm.tagEventOptional")}
                  </span>
                );
              }
              const color = eventTypeById.get(ev.eventTypeId)?.color ?? "var(--muted-foreground)";
              return (
                <span
                  className={cn(
                    "flex min-w-0 items-center gap-2",
                    isMobile && "text-muted-foreground ms-auto",
                  )}
                >
                  {" "}
                  <span
                    className="h-2.5 w-2.5 shrink-0 rounded-full"
                    style={{ backgroundColor: color }}
                    aria-hidden="true"
                  />
                  <span className="truncate">{ev.name}</span>
                </span>
              );
            })()}
            {pickerChevron}
          </Button>
        }
      />
    </FormItem>
  );

  const savedPayee: PayeeValue | null = activity?.payee ? { id: activity.payee.id } : null;
  const payeeField = (!activity || hasPayee(activity)) && (
    <FormItem className={cn(isMobile && "gap-0")}>
      <FormLabel className={cn(isMobile && "sr-only")}>{t("spending:payees.payee")}</FormLabel>
      <PayeeField
        value={
          payeeChange === "automatic" ? null : payeeChange === undefined ? savedPayee : payeeChange
        }
        onChange={(next) => setPayeeChange(next ?? (activity ? null : undefined))}
        canCreate
        suggestedName={activity?.suggestedPayeeName}
        canClear={!!activity || !!payeeChange}
        // Only a choice made by hand has something to reset: a saved one is
        // found again when saved, and an unsaved one is dropped.
        onResume={
          activity?.payeeByHand
            ? () => setPayeeChange("automatic")
            : activity && payeeChange !== undefined
              ? () => setPayeeChange(undefined)
              : undefined
        }
        rowLabel={isMobile ? t("spending:payees.payee") : undefined}
        className={isMobile ? formRowClassName : pickerTriggerClassName}
      />
    </FormItem>
  );

  const descriptionField = (
    <FormField
      control={form.control}
      name="description"
      render={({ field }) => (
        <FormItem>
          <FormLabel className={cn(isMobile && "px-4 pt-3.5 text-base font-normal")}>
            {t("activity:detail.description")}
          </FormLabel>
          <FormControl>
            <Textarea
              dir="auto"
              rows={2}
              className={cn(
                "resize-none",
                isMobile &&
                  "min-h-16 rounded-none border-0 bg-transparent px-4 pt-1 shadow-none pointer-coarse:focus-visible:outline-none dark:bg-transparent",
              )}
              {...field}
              value={field.value ?? ""}
            />
          </FormControl>
          <FormMessage className={cn(isMobile && "px-4 pb-2")} />
        </FormItem>
      )}
    />
  );

  const notesField = (
    <FormField
      control={form.control}
      name="notes"
      render={({ field }) => (
        <FormItem>
          {/* Labelled on phones too: the placeholder alone does not say what goes here. */}
          <FormLabel className={cn(isMobile && "px-4 pt-3.5 text-base font-normal")}>
            {t("activity:detail.notes")}
          </FormLabel>
          <FormControl>
            <Textarea
              className={cn(
                "resize-none",
                isMobile &&
                  "min-h-16 rounded-none border-0 bg-transparent px-4 pt-1 shadow-none pointer-coarse:focus-visible:outline-none dark:bg-transparent",
              )}
              {...field}
            />
          </FormControl>
          <FormMessage className={cn(isMobile && "px-4 pb-2")} />
        </FormItem>
      )}
    />
  );

  // On phones the amount leads the form, large and centred.
  const amountHero = (
    <FormField
      control={form.control}
      name="amount"
      render={({ field }) => (
        <FormItem className="items-center gap-1 py-2 text-center">
          <FormLabel className="sr-only">{t("common:amount")}</FormLabel>
          <div
            className="font-heading relative w-full text-[length:var(--text-display)] leading-[1.1] tracking-[-0.03em] tabular-nums"
            onPointerDown={() => setAmountTapped(true)}
            onFocus={() => setAmountFocused(true)}
          >
            <FormControl>
              <MoneyInput
                ref={amountInputRef}
                value={field.value}
                onValueChange={(v: number | undefined) => field.onChange(v ?? null)}
                placeholder=""
                prefix={amountSign}
                onBlur={() => {
                  setAmountFocused(false);
                  setAmountTapped(false);
                  field.onBlur();
                }}
                className={cn(
                  "font-heading h-auto border-0 bg-transparent px-0 text-center text-[length:var(--text-display)] leading-[1.1] tracking-[-0.03em] tabular-nums shadow-none focus-visible:outline-none dark:bg-transparent",
                  amountColor,
                )}
              />
            </FormControl>
            {/* The "0" hint sits beside the field rather than in it: an empty centred
                field puts its caret at the centre, so while a caret shows the hint
                moves just before it instead of under it. */}
            {field.value === null && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 flex items-center justify-center"
              >
                <span
                  className={cn(
                    "text-muted-foreground/60",
                    amountFocused &&
                      "-translate-x-[calc(50%+0.06em)] rtl:translate-x-[calc(50%+0.06em)]",
                  )}
                >
                  0
                </span>
                {isIOS && amountFocused && !amountTapped && (
                  <span
                    data-amount-caret
                    className="bg-primary absolute start-1/2 h-[0.8em] w-0.5 animate-[caret-blink_1.1s_step-end_infinite] rounded-full motion-reduce:animate-none"
                  />
                )}
              </span>
            )}
          </div>
          {selectedAccount?.currency && (
            <FormDescription>
              {[selectedAccount.currency, amountDirection].filter(Boolean).join(" · ")}
            </FormDescription>
          )}
          <FormMessage />
        </FormItem>
      )}
    />
  );

  const desktopFields = (
    <div className="space-y-4">
      {reviewNotice}
      {isQuickEntry && amountField}
      {showChoiceFields && (
        <>
          {accountField}
          {!isQuickEntry && (
            <>
              {isMobileCreate ? (
                typeGridField
              ) : (
                <>
                  {typeSelectField}
                  {typeChangeNotice}
                  {linkField}
                  {/* Transfer button — creation only, redirects to the full transfer form */}
                  {transferButtonField}
                </>
              )}
              {isMobileCreate && transferCard}
            </>
          )}
        </>
      )}
      {showDetailsFields && (
        <>
          {dateField}
          {!isQuickEntry && amountField}
          {payeeField}
          {categoryField}
          {eventField}
          {descriptionField}
          {notesField}
          {/* Collapsed by default, so the everyday case — a charge in
    the account's own currency — never sees it. Open, it
    covers a foreign charge on a domestic card, which the
    backend has always stored but the form could not enter.
    The payee and the texts stay outside: they are what
    identifies a spending row, not an advanced detail. */}
          <AdvancedOptionsSection
            currencyName="currency"
            fxRateName="fxRate"
            accountCurrency={selectedAccount?.currency}
            baseCurrency={baseCurrency}
            showSubtype={false}
            variant={isMobile ? "mobile" : "desktop"}
            dashed
          />
        </>
      )}
    </div>
  );

  // Phones: the amount first, then iOS-style rows that open as screens of the
  // sheet; currency and FX sit behind one row instead of a collapsible box.
  const mobileFields = (
    <div className="space-y-4 p-4">
      {reviewNotice}
      {(isQuickEntry || showDetailsFields) && amountHero}
      {showChoiceFields && isMobileCreate && !isQuickEntry ? (
        <>
          <FormRowGroup>{accountField}</FormRowGroup>
          {typeGridField}
          {transferCard}
        </>
      ) : (
        <FormRowGroup>
          {showChoiceFields && accountField}
          {showChoiceFields && !isQuickEntry && !isMobileCreate && typeSelectField}
          {showDetailsFields && dateField}
          {showDetailsFields && payeeField}
          {showDetailsFields && categoryField}
          {showDetailsFields && eventField}
        </FormRowGroup>
      )}
      {showChoiceFields && !isQuickEntry && !isMobileCreate && typeChangeNotice}
      {showChoiceFields && !isQuickEntry && !isMobileCreate && linkField && (
        <FormRowGroup>{linkField}</FormRowGroup>
      )}
      {showChoiceFields && !isQuickEntry && !isMobileCreate && transferButtonField}
      {showDetailsFields && (
        <>
          <FormRowGroup>
            {descriptionField}
            {notesField}
          </FormRowGroup>
          <FormRowGroup>
            <button
              type="button"
              className={formRowClassName}
              aria-haspopup="dialog"
              aria-expanded={moreOptionsOpen}
              onClick={() => setMoreOptionsOpen(true)}
            >
              <FormRowLabel>{t("activity:form.advanced_options")}</FormRowLabel>
              <FormRowValue>{form.watch("currency") || selectedAccount?.currency}</FormRowValue>
              <Icons.ChevronRight
                className="h-4 w-4 shrink-0 opacity-50 rtl:rotate-180"
                aria-hidden="true"
              />
            </button>
          </FormRowGroup>
          <SheetScreen
            open={moreOptionsOpen}
            onOpenChange={setMoreOptionsOpen}
            title={t("activity:form.advanced_options")}
          >
            <div className="min-h-0 flex-1 overflow-y-auto p-4">
              <AdvancedOptionsSection
                currencyName="currency"
                fxRateName="fxRate"
                accountCurrency={selectedAccount?.currency}
                baseCurrency={baseCurrency}
                showSubtype={false}
                variant="mobile"
                bare
              />
            </div>
          </SheetScreen>
        </>
      )}
    </div>
  );

  return (
    <>
      <Sheet open={open} onOpenChange={handleSheetOpenChange}>
        <SheetContent
          side={isMobile ? "bottom" : "inline-end"}
          // Opening focuses the sheet's first control, which would take focus from
          // the amount; the effect above covers moving on from the type step.
          initialFocus={focusAmountOnShow ? amountInputRef : undefined}
          className={cn(
            isMobile
              ? "rounded-t-4xl mx-1 flex flex-col overflow-hidden p-0 [--overlay-max-height:90dvh]"
              : "flex w-full flex-col overflow-hidden sm:max-w-md",
          )}
        >
          <SheetHeader
            floating={isMobile}
            className={cn("shrink-0", isMobile && "px-6 py-4 text-center")}
          >
            <div className={cn(isMobile && "flex flex-col items-center space-y-2")}>
              <SheetTitle>
                {isEditing
                  ? t("spending:cashForm.editTitle")
                  : intent === "expense"
                    ? t("spending:cashForm.addExpense")
                    : intent === "income"
                      ? t("spending:cashForm.addIncome")
                      : t("spending:cashForm.addTitle")}
              </SheetTitle>
              {isMobileCreate && !isQuickEntry && (
                <div className="flex gap-1.5">
                  {[1, 2].map((step) => (
                    <div
                      key={step}
                      className={cn(
                        "h-1.5 w-10 rounded-full transition-colors",
                        step === currentStep
                          ? "bg-primary"
                          : step < currentStep
                            ? "bg-primary/50"
                            : "bg-muted",
                      )}
                    />
                  ))}
                </div>
              )}
              {!isMobileCreate && (
                <SheetDescription>
                  {isEditing
                    ? t("spending:cashForm.editDescription")
                    : t("spending:cashForm.addDescription")}
                </SheetDescription>
              )}
            </div>
          </SheetHeader>
          <Form {...form}>
            <form
              onSubmit={form.handleSubmit((v) => saveMutation.mutate(v))}
              className={cn(
                isMobile
                  ? "flex min-h-0 flex-auto flex-col"
                  : "mt-6 min-h-0 flex-1 overflow-y-auto px-1 pb-1",
              )}
            >
              {/* On phones the header floats over this scroll area, which starts below it. */}
              <div
                className={cn(
                  isMobile &&
                    "pt-(--sheet-header-height) scroll-pt-(--sheet-header-height) min-h-0 flex-auto overflow-y-auto",
                )}
              >
                {isMobile ? mobileFields : desktopFields}
              </div>

              {isMobile ? (
                <SheetFooter className="shrink-0 border-t px-6 py-4 shadow-[0_-4px_6px_-1px_rgba(0,0,0,0.05)]">
                  <div className="flex w-full gap-3">
                    {currentStep > 1 && !isEditing && !isQuickEntry && (
                      <Button
                        type="button"
                        variant="outline"
                        onClick={() => setCurrentStep(1)}
                        className="flex-1"
                        disabled={saveMutation.isPending}
                      >
                        <Icons.ArrowLeft className="me-2 h-4 w-4 rtl:rotate-180" />
                        {t("common:back")}
                      </Button>
                    )}

                    {/* Separate keys: reusing one element would turn the pressed Next into a
                      submit button before the click's default action runs, which submits. */}
                    {currentStep < 2 && !isEditing && !isQuickEntry ? (
                      <Button
                        key="next"
                        type="button"
                        onClick={handleMobileNext}
                        className="flex-1 font-medium"
                        disabled={!watchAccountId}
                      >
                        {t("common:next")}
                        <Icons.ArrowRight className="ms-2 h-4 w-4 rtl:rotate-180" />
                      </Button>
                    ) : (
                      <Button
                        key="submit"
                        type="submit"
                        className="flex-1 font-medium"
                        disabled={saveMutation.isPending}
                      >
                        {saveMutation.isPending ? (
                          <Spinner className="me-2 h-4 w-4" />
                        ) : (
                          <Icons.Check className="me-2 h-4 w-4" />
                        )}
                        {isEditing
                          ? t("spending:cashForm.updateTransaction")
                          : intent === "expense"
                            ? t("spending:cashForm.addExpense")
                            : intent === "income"
                              ? t("spending:cashForm.addIncome")
                              : t("spending:cashForm.createTransaction")}
                      </Button>
                    )}
                  </div>
                </SheetFooter>
              ) : (
                <SheetFooter className="gap-2 pt-4">
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => handleSheetOpenChange(false)}
                    disabled={saveMutation.isPending}
                  >
                    {t("common:cancel")}
                  </Button>
                  <Button type="submit" disabled={saveMutation.isPending}>
                    {saveMutation.isPending ? (
                      <>
                        <Spinner className="me-2 h-4 w-4" />
                        {t("spending:common.saving")}
                      </>
                    ) : isEditing ? (
                      t("spending:common.update")
                    ) : (
                      t("spending:common.create")
                    )}
                  </Button>
                </SheetFooter>
              )}
            </form>
          </Form>
        </SheetContent>
      </Sheet>
      <DiscardChangesDialog
        open={confirmDiscard}
        onOpenChange={setConfirmDiscard}
        onDiscard={() => onOpenChange(false)}
      />
      <DiscardChangesDialog
        open={!!pendingLink}
        onOpenChange={(next) => !next && setPendingLink(null)}
        onDiscard={() => {
          const counterpartId = pendingLink?.counterpartId;
          setPendingLink(null);
          onOpenChange(false);
          onLinkTransfer?.(counterpartId);
        }}
      />
    </>
  );
}
