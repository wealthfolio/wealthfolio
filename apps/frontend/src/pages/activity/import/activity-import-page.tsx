import { getAccounts, logger } from "@/adapters";
import { useIsMobileViewport, usePlatform } from "@/hooks/use-platform";
import { canImportCSV } from "@/lib/activity-restrictions";
import { QueryKeys } from "@/lib/query-keys";
import type { Account, ImportMappingData } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import {
  AlertFeedback,
  Page,
  PageContent,
  PageHeader,
  useLocalizationSettings,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card, CardHeader } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { AnimatePresence, motion } from "motion/react";
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useSearchParams } from "react-router-dom";
import { useBackNavigation, useLeaveGuard } from "@/pages/layouts/mobile-stack/use-mobile-stack";

// Context
import {
  ImportProvider,
  nextStep,
  prevStep,
  setDraftActivities,
  setMapping,
  setStepOrder,
  useImportContext,
  type DraftActivity,
  type ImportStep,
} from "./context";
import { interpretStatementDrafts } from "./utils/statement-drafts";
import { importerForTemplate } from "./utils/statement-importers";
import { createDefaultActivityMapping } from "./utils/default-activity-template";
import { getMappingBlockers, hasMappingBlockers } from "./utils/mapping-blockers";

// Components
import { CancelConfirmationDialog } from "./components/cancel-confirmation-dialog";
import { countReviewReady } from "./components/import-review-list-utils";
import { PhoneStepBar } from "./components/phone-step-bar";
import { PhoneStepProgress } from "./components/phone-step-progress";
import { ReviewFocusContext, type ReviewFocusRequest } from "./components/review-focus";
import { StepNavigation } from "./components/step-navigation";
import { WizardStepIndicator, type WizardStep } from "./components/wizard-step-indicator";
import { ImportHelpPopover } from "./import-help";

// Steps
import { AssetReviewStep } from "./steps/asset-review-step";
import { ConfirmStep } from "./steps/confirm-step";
import { ContextResultStep } from "./steps/context-result-step";
import { MappingStepUnified } from "./steps/mapping-step-unified";
import { StatementAccountStep } from "./steps/statement-account-step";
import { ReviewStep } from "./steps/review-step";
import { UploadStep } from "./steps/upload-step";

// Holdings Import Steps
import { HoldingsConfirmStep } from "./steps/holdings-confirm-step";
import { HoldingsFormat, HoldingsMappingStep } from "./steps/holdings-mapping-step";
import { HoldingsReviewStep } from "./steps/holdings-review-step";

// Constants
import { ImportFormat } from "@/lib/constants";
import { computeFieldMappings } from "./hooks/use-import-mapping";
import {
  buildSyntheticDraftsFromHoldings,
  canProceedFromAssetReviewStep,
  holdingsImportHasAssets,
} from "./utils/asset-review-utils";
import { assignCsvAccounts, collectCsvAccountValues } from "./utils/account-matching";
import { buildStatementMapping, statementAccountsResolved } from "./utils/statement-accounts";
import { isFieldMapped } from "./utils/draft-utils";
import {
  getActivityImportProfileForImportContext,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  sanitizeFieldMappingsForImportProfile,
  sanitizeImportMappingForProfile,
  type ActivityImportProfile,
} from "./utils/activity-import-profile";

// ─────────────────────────────────────────────────────────────────────────────
// Step Configuration
// ─────────────────────────────────────────────────────────────────────────────

type StepComponent = React.ComponentType<{
  fieldMappings: ImportMappingData["fieldMappings"];
}>;

const STEP_COMPONENTS: Record<ImportStep, StepComponent> = {
  upload: UploadStep,
  mapping: MappingStepUnified,
  assets: () => <AssetReviewStep />,
  review: ReviewStep,
  confirm: ConfirmStep,
  result: ContextResultStep,
};

// A typed statement (OFX) has fixed columns, so its mapping step only assigns accounts.
const STATEMENT_STEP_COMPONENTS: Record<ImportStep, StepComponent> = {
  ...STEP_COMPONENTS,
  mapping: StatementAccountStep,
};

function HoldingsAssetReviewStep() {
  return <AssetReviewStep isHoldingsMode />;
}

// Holdings import steps (for HOLDINGS-mode accounts)
const HOLDINGS_STEP_COMPONENTS: Record<ImportStep, StepComponent> = {
  upload: UploadStep,
  mapping: HoldingsMappingStep,
  assets: HoldingsAssetReviewStep,
  review: HoldingsReviewStep,
  confirm: HoldingsConfirmStep,
  result: ContextResultStep,
};

// Holdings import required fields
const HOLDINGS_REQUIRED_FIELDS: HoldingsFormat[] = [
  HoldingsFormat.DATE,
  HoldingsFormat.SYMBOL,
  HoldingsFormat.QUANTITY,
];

/**
 * Check if a step can proceed to the next step (for activity import)
 */
export function useStepValidation(
  isHoldingsMode: boolean,
  importProfile: ActivityImportProfile,
  accounts?: Account[],
) {
  const { state } = useImportContext();

  return useMemo(() => {
    const { step, file, headers, parsedRows, mapping, draftActivities } = state;

    switch (step) {
      case "upload":
        // Can proceed if file is uploaded and parsed successfully
        if (isHoldingsMode && state.statementFormat) return false;
        return file !== null && headers.length > 0 && parsedRows.length > 0;

      case "mapping": {
        if (isHoldingsMode) {
          // Holdings mode: only check required fields are mapped.
          // Symbol resolution happens in the asset review step.
          if (!mapping) return false;
          return HOLDINGS_REQUIRED_FIELDS.every((field) =>
            isFieldMapped(mapping.fieldMappings[field], headers),
          );
        }

        // Activity mode: existing validation logic
        // Columns are found with lastIndexOf: when two share a name, draft
        // creation and the preview read the last one, so the check must too.
        if (!mapping) return false;
        if (state.statementFormat) {
          // A typed statement maps nothing but its accounts.
          return statementAccountsResolved(
            state.statementAccounts,
            mapping.accountMappings,
            new Set((accounts ?? []).map((account) => account.id)),
          );
        }
        // The same rules name what's missing on a phone (see getMappingBlockers).
        return !hasMappingBlockers(
          getMappingBlockers({
            headers,
            parsedRows,
            mapping,
            skippedRowIndexes: state.skippedRowIndexes,
            accountId: state.accountId ?? "",
            accountIds: new Set((accounts ?? []).map((account) => account.id)),
            importProfile,
            selectedTemplateId: state.selectedTemplateId,
            detectedImporters: state.detectedImporters,
          }),
        );
      }

      case "assets":
        return canProceedFromAssetReviewStep({
          isHoldingsMode,
          parsedRowCount: parsedRows.length,
          draftActivities,
          isPreviewingAssets: state.isPreviewingAssets,
          assetPreviewError: state.assetPreviewError,
          assetPreviewItems: state.assetPreviewItems,
        });

      case "review":
        if (isHoldingsMode) {
          // Holdings mode: can proceed if we have parsed rows and backend check passed
          return parsedRows.length > 0 && state.holdingsCheckPassed;
        }
        return draftActivities.length > 0 && !state.isValidating && !state.validationError;

      case "confirm":
        // This step handles its own navigation via the import button
        return false;

      case "result":
        // Final step, no next
        return false;

      default:
        return false;
    }
  }, [accounts, state, isHoldingsMode, importProfile]);
}

// ─────────────────────────────────────────────────────────────────────────────
// Wizard Content Component
// ─────────────────────────────────────────────────────────────────────────────

function ImportWizardContent() {
  const { state, dispatch, validateDrafts, previewAssets } = useImportContext();
  const navigate = useNavigate();
  const goBack = useBackNavigation();
  const { t } = useTranslation();
  const { formatDecimal } = useNumberFormatting();
  const { timezone } = useLocalizationSettings();
  const { isMobile } = usePlatform();
  // Phones get their own layout: one page scroll, a thin progress bar and the
  // actions in a bar kept above the tab bar.
  const isPhone = useIsMobileViewport();

  const STEPS: WizardStep[] = useMemo(
    () => [
      { id: "upload", label: t("activity:import.steps.upload") },
      { id: "mapping", label: t("activity:import.steps.mapping") },
      { id: "assets", label: t("activity:import.steps.reviewAssets") },
      { id: "review", label: t("activity:import.steps.reviewActivities") },
      { id: "confirm", label: t("activity:import.steps.import") },
    ],
    [t],
  );

  const TRANSACTION_STEPS: WizardStep[] = useMemo(
    () => [
      { id: "upload", label: t("activity:import.steps.upload") },
      { id: "mapping", label: t("activity:import.steps.mapping") },
      { id: "review", label: t("activity:import.steps.reviewTransactions") },
      { id: "confirm", label: t("activity:import.steps.import") },
    ],
    [t],
  );
  const isStatement = state.statementFormat !== null;

  const HOLDINGS_STEPS: WizardStep[] = useMemo(
    () => [
      { id: "upload", label: t("activity:import.steps.upload") },
      { id: "mapping", label: t("activity:import.steps.mapping") },
      { id: "assets", label: t("activity:import.steps.reviewAssets") },
      { id: "review", label: t("activity:import.steps.reviewHoldings") },
      { id: "confirm", label: t("activity:import.steps.import") },
    ],
    [t],
  );

  // Cash-only holdings imports have no securities to resolve, so the asset review
  // step is omitted entirely (see holdingsImportHasAssets).
  const HOLDINGS_STEPS_CASH_ONLY: WizardStep[] = useMemo(
    () => [
      { id: "upload", label: t("activity:import.steps.upload") },
      { id: "mapping", label: t("activity:import.steps.mapping") },
      { id: "review", label: t("activity:import.steps.reviewHoldings") },
      { id: "confirm", label: t("activity:import.steps.import") },
    ],
    [t],
  );

  const [showCancelDialog, setShowCancelDialog] = useState(false);
  // Mid-import, Android's Back and tapping the tab again ask before discarding,
  // as the page's own back and cancel buttons do; agreeing makes the leave they
  // asked for.
  const heldLeave = useRef<(() => void) | null>(null);
  // On a phone, Android's Back steps back through the wizard like the header's
  // back arrow; only leaving it altogether asks first.
  const stepBackRef = useRef<(() => boolean) | null>(null);
  // A chosen file counts too: Back from Mapping returns to Upload with the file
  // and its mapping kept.
  const holdsWork = state.step !== "result" && (state.step !== "upload" || state.file !== null);
  useLeaveGuard(holdsWork, (proceed, via) => {
    if (via === "back" && stepBackRef.current?.()) return;
    heldLeave.current = proceed;
    setShowCancelDialog(true);
  });
  const [isNextLoading, setIsNextLoading] = useState(false);
  // Continue with errors left asks the review step to show them.
  const [reviewFocus, setReviewFocus] = useState<ReviewFocusRequest | null>(null);

  // Fetch accounts to determine tracking mode based on selected account
  const { data: accounts } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS],
    queryFn: () => getAccounts(),
  });

  // Determine if the selected account is in HOLDINGS mode
  const selectedAccount = useMemo(() => {
    if (!state.accountId || !accounts) return undefined;
    return accounts.find((a: Account) => a.id === state.accountId);
  }, [state.accountId, accounts]);

  const isHoldingsMode = useMemo(() => {
    return selectedAccount?.trackingMode === "HOLDINGS";
  }, [selectedAccount]);
  const importProfile = useMemo(
    () =>
      getActivityImportProfileForImportContext({
        defaultAccountId: state.accountId,
        accounts,
        headers: state.headers,
        parsedRows: state.parsedRows,
        fieldMappings: state.mapping?.fieldMappings,
        accountMappings: state.mapping?.accountMappings,
      }),
    [
      accounts,
      state.accountId,
      state.headers,
      state.mapping?.accountMappings,
      state.mapping?.fieldMappings,
      state.parsedRows,
    ],
  );
  const isTransactionImport = isTransactionImportProfile(importProfile);
  const importer = importerForTemplate(state.selectedTemplateId);
  const savedFields = state.mapping?.fieldMappings;
  // Keep the user's full mapping for Back and use only the active fields downstream.
  const fieldMappings = useMemo(
    () =>
      isHoldingsMode || isStatement || importer
        ? (savedFields ?? {})
        : sanitizeFieldMappingsForImportProfile(savedFields, importProfile),
    [importProfile, importer, isHoldingsMode, isStatement, savedFields],
  );

  const isCsvImportAllowed = canImportCSV(selectedAccount);
  const isHoldingsValidationLoading =
    isHoldingsMode && state.step === "review" && state.isValidating;

  const canProceed = useStepValidation(isHoldingsMode, importProfile, accounts);

  // Cash-only holdings imports have no securities to resolve, so the asset review
  // step is dropped from the wizard for them (mapping → review directly).
  const holdingsHasAssets = useMemo(() => {
    if (!isHoldingsMode || !state.mapping) return false;
    return holdingsImportHasAssets(
      state.headers,
      state.parsedRows,
      state.mapping,
      state.accountId,
      state.parseConfig.defaultCurrency,
    );
  }, [
    isHoldingsMode,
    state.mapping,
    state.headers,
    state.parsedRows,
    state.accountId,
    state.parseConfig.defaultCurrency,
  ]);

  // Select the appropriate steps and components based on mode
  // A typed statement's mapping step only assigns accounts; the list stays
  // memoized because the step order is synced from it.
  const activitySteps = useMemo(() => {
    const base = isTransactionImport ? TRANSACTION_STEPS : STEPS;
    if (!isStatement) return base;
    return base.map((step) =>
      step.id === "mapping" ? { ...step, label: t("activity:import.steps.assignAccounts") } : step,
    );
  }, [STEPS, TRANSACTION_STEPS, isStatement, isTransactionImport, t]);
  const steps = isHoldingsMode
    ? holdingsHasAssets
      ? HOLDINGS_STEPS
      : HOLDINGS_STEPS_CASH_ONLY
    : activitySteps;
  const stepComponents = isHoldingsMode
    ? HOLDINGS_STEP_COMPONENTS
    : isStatement
      ? STATEMENT_STEP_COMPONENTS
      : STEP_COMPONENTS;

  useEffect(() => {
    dispatch(setStepOrder([...steps.map((step) => step.id), "result"]));
  }, [dispatch, steps]);

  // Step navigation
  const currentStepIndex = useMemo(
    () => steps.findIndex((s) => s.id === state.step),
    [state.step, steps],
  );

  // Not while Continue is still working: its result would land on the step Back opened.
  const canGoBack = currentStepIndex > 0 && state.step !== "result" && !isNextLoading;
  const canGoNext = canProceed;

  // Show navigation buttons only on certain steps
  // ConfirmStep and ResultStep handle their own navigation
  const showNavigation = !["confirm", "result"].includes(state.step);

  // Get current step component
  const CurrentStepComponent = stepComponents[state.step];

  // Handlers
  const handleNext = useCallback(() => {
    void (async () => {
      if (!canGoNext) return;

      if (state.step === "upload" && state.statementFormat && !isHoldingsMode) {
        dispatch(
          setMapping(
            buildStatementMapping(
              state.statementAccounts,
              state.accountId,
              accounts ?? [],
              state.mapping,
            ),
          ),
        );
      } else if (state.step === "upload" && state.headers.length > 0 && !isHoldingsMode) {
        const mergedFieldMappings = computeFieldMappings(
          state.headers,
          state.mapping?.fieldMappings,
          importProfile,
        );
        const existingAccountMappings = state.mapping?.accountMappings ?? {};
        // Without an account column, pre-fill accountMappings[""] with the selected account so
        // every row resolves without requiring manual per-row assignment. With one, resolve its
        // values against existing accounts so exact matches need no manual assignment either, and
        // send a file's only account to the selected one.
        const accountMappings =
          !mergedFieldMappings[ImportFormat.ACCOUNT] &&
          state.accountId &&
          !existingAccountMappings[""]
            ? { ...existingAccountMappings, "": state.accountId }
            : assignCsvAccounts(
                collectCsvAccountValues(
                  state.parsedRows,
                  state.headers,
                  mergedFieldMappings[ImportFormat.ACCOUNT],
                ),
                accounts ?? [],
                existingAccountMappings,
                state.accountId,
              );
        dispatch(
          setMapping(
            sanitizeImportMappingForProfile(
              {
                ...(state.mapping ??
                  createDefaultActivityMapping(state.accountId || "", importProfile)),
                fieldMappings: mergedFieldMappings,
                accountMappings,
              },
              importProfile,
            ),
          ),
        );
      }

      if (state.step === "mapping" && state.mapping && state.parsedRows.length > 0) {
        if (isHoldingsMode) {
          // Holdings mode: build synthetic drafts for asset review
          const drafts = buildSyntheticDraftsFromHoldings(
            state.headers,
            state.parsedRows,
            state.mapping,
            state.accountId,
            state.parseConfig.defaultCurrency,
          );
          dispatch(setDraftActivities(drafts));
          dispatch({ type: "SET_ASSET_PREVIEW_ITEMS", payload: [] });
          dispatch({ type: "CLEAR_PENDING_IMPORT_ASSETS" });
          dispatch(nextStep());
          void previewAssets(drafts, { revision: state.draftRevision + 1 });
          return;
        }

        // Activity mode: the backend interprets the file; review adds accounts and validation.
        if (!state.file) return;
        const validAccountIds = new Set((accounts ?? []).map((account) => account.id));
        const accountTypeById = new Map<string, string>(
          (accounts ?? []).map((account) => [account.id, account.accountType]),
        );
        let drafts: DraftActivity[];
        setIsNextLoading(true);
        try {
          drafts = await interpretStatementDrafts(
            state.file,
            state.parseConfig,
            {
              fieldMappings,
              activityMappings: isTransactionImportProfile(importProfile)
                ? mergeActivityMappingsForImportProfile(
                    state.mapping.activityMappings,
                    importProfile,
                  )
                : state.mapping.activityMappings,
              symbolMappings: state.mapping.symbolMappings,
              symbolMappingMeta: state.mapping.symbolMappingMeta || {},
              skippedRowIndexes: state.skippedRowIndexes,
              ignoreAssetFields: isTransactionImportProfile(importProfile),
            },
            {
              parsedRows: state.parsedRows,
              headers: state.headers,
              fieldMappings,
              accountMappings: state.mapping.accountMappings || {},
              defaultCurrency: state.parseConfig.defaultCurrency,
              defaultAccountId: state.accountId,
              validAccountIds,
              accountTypeById,
              timezone,
            },
            importer,
          );
        } catch (error) {
          logger.error("Failed to interpret the import file.");
          toast({
            title: t("activity:import.upload.failedToParse"),
            description: error instanceof Error ? error.message : String(error),
            variant: "destructive",
          });
          return;
        } finally {
          setIsNextLoading(false);
        }
        dispatch(setDraftActivities(drafts));
        dispatch({ type: "SET_ASSET_PREVIEW_ITEMS", payload: [] });
        dispatch({ type: "CLEAR_PENDING_IMPORT_ASSETS" });
        dispatch(nextStep());
        if (importProfile.assetResolutionEnabled) {
          void previewAssets(drafts, { revision: state.draftRevision + 1 }); // fire-and-forget: assets step shows spinner
        } else {
          void validateDrafts(drafts, { revision: state.draftRevision + 1 });
        }
        return;
      }

      if (state.step === "assets") {
        if (isHoldingsMode) {
          // Holdings mode: just advance to review step (no validateDrafts needed)
          dispatch(nextStep());
          return;
        }
        setIsNextLoading(true);
        try {
          const result = await validateDrafts(state.draftActivities);
          if (!result.ok) return; // network/race error only — activity errors are shown in review step
          dispatch(nextStep());
        } finally {
          setIsNextLoading(false);
        }
        return;
      }

      if (state.step === "review" && !isHoldingsMode) {
        // Say why nothing happened, and show the rows that hold it up.
        const showBlockedRows = () => {
          toast({
            title: t("activity:import.review.continueBlockedTitle"),
            description: t("activity:import.review.continueBlockedDescription"),
            variant: "destructive",
          });
          setReviewFocus((current) => ({ nonce: (current?.nonce ?? 0) + 1 }));
        };
        // Unchanged since the last check: its results still stand.
        if (state.lastValidatedRevision === state.draftRevision) {
          if (state.draftActivities.some((d) => d.status === "error")) showBlockedRows();
          else dispatch(nextStep());
          return;
        }
        setIsNextLoading(true);
        try {
          const result = await validateDrafts(state.draftActivities);
          if (!result.ok) return;
          if (result.hasErrors) {
            showBlockedRows();
            return;
          }
        } finally {
          setIsNextLoading(false);
        }
      }

      dispatch(nextStep());
    })();
  }, [
    dispatch,
    canGoNext,
    state.step,
    state.statementFormat,
    state.headers,
    state.mapping,
    state.accountId,
    state.parsedRows,
    state.statementAccounts,
    state.skippedRowIndexes,
    state.parseConfig,
    state.file,
    state.draftActivities,
    state.draftRevision,
    state.lastValidatedRevision,
    accounts,
    isHoldingsMode,
    importProfile,
    importer,
    fieldMappings,
    timezone,
    validateDrafts,
    previewAssets,
    t,
  ]);

  const handleBack = useCallback(() => {
    if (canGoBack) {
      dispatch(prevStep());
    }
  }, [dispatch, canGoBack]);

  // A phone's back steps back through the wizard; false when there's no step to go back to.
  stepBackRef.current = isPhone
    ? () => {
        if (isNextLoading) return true;
        if (!canGoBack) return false;
        dispatch(prevStep());
        return true;
      }
    : null;

  const handleCancelClick = useCallback(() => {
    // On first step or result step, just navigate back without confirmation
    if (state.step === "upload" || state.step === "result") {
      goBack();
    } else {
      // Show confirmation dialog for other steps
      heldLeave.current = null;
      setShowCancelDialog(true);
    }
  }, [state.step, goBack]);

  const handleHeaderBack = useCallback(() => {
    if (isPhone && isNextLoading) return;
    if (isPhone && canGoBack) {
      dispatch(prevStep());
      return;
    }
    // Leaving Upload with a file chosen asks first, as Android's Back does
    if (isPhone && holdsWork) {
      heldLeave.current = null;
      setShowCancelDialog(true);
      return;
    }
    handleCancelClick();
  }, [isPhone, isNextLoading, canGoBack, holdsWork, dispatch, handleCancelClick]);

  // Each step opens at its top, not where the last one was scrolled to.
  const stepTopRef = useRef<HTMLDivElement>(null);
  const shownStep = useRef(state.step);
  useEffect(() => {
    if (shownStep.current === state.step) return;
    shownStep.current = state.step;
    let element = stepTopRef.current?.parentElement ?? null;
    while (element) {
      if (/(auto|scroll)/.test(getComputedStyle(element).overflowY)) {
        element.scrollTop = 0;
        if (!isPhone) return;
      }
      element = element.parentElement;
    }
  }, [state.step, isPhone]);

  // What the phone's action bar says about the step.
  const reviewCounts = useMemo(
    () => countReviewReady(state.draftActivities),
    [state.draftActivities],
  );
  const assetsToFix = useMemo(
    () => state.assetPreviewItems.filter((item) => item.status === "NEEDS_FIXING").length,
    [state.assetPreviewItems],
  );
  const reviewValidated = state.lastValidatedRevision === state.draftRevision;
  const phoneCaption =
    state.step === "review" && !isHoldingsMode && state.draftActivities.length > 0
      ? reviewCounts.toFix > 0
        ? t("activity:import.phone.readyAndToFix", {
            ready: formatDecimal(reviewCounts.ready),
            count: reviewCounts.toFix,
          })
        : t("activity:import.phone.ready", { count: reviewCounts.ready })
      : state.step === "assets" && assetsToFix > 0
        ? t("activity:import.phone.assetsToFix", { count: assetsToFix })
        : undefined;
  const phoneNextLabel =
    state.step === "review" && !isHoldingsMode && reviewValidated && reviewCounts.toFix > 0
      ? t("activity:import.phone.fixRows", { count: reviewCounts.toFix })
      : undefined;

  const handleConfirmCancel = useCallback(() => {
    const leave = heldLeave.current ?? goBack;
    heldLeave.current = null;
    leave();
  }, [goBack]);

  // Get step-specific next button label
  const getNextLabel = useCallback(() => {
    switch (state.step) {
      case "upload":
        return isStatement
          ? t("activity:import.steps.assignAccounts")
          : t("activity:import.toolbar.configureMapping");
      case "mapping":
        if (isTransactionImport) return t("activity:import.steps.reviewTransactions");
        if (isHoldingsMode && !holdingsHasAssets) return t("activity:import.steps.reviewHoldings");
        return t("activity:import.steps.reviewAssets");
      case "assets":
        return isHoldingsMode
          ? t("activity:import.steps.reviewHoldings")
          : t("activity:import.steps.reviewActivities");
      case "review":
        return state.lastValidatedRevision === state.draftRevision
          ? t("activity:import.toolbar.continueToImport")
          : t("activity:import.toolbar.revalidateAndContinue");
      default:
        return t("activity:import.toolbar.continue");
    }
  }, [
    state.step,
    isStatement,
    isHoldingsMode,
    holdingsHasAssets,
    isTransactionImport,
    state.lastValidatedRevision,
    state.draftRevision,
    t,
  ]);

  // Page title
  const pageTitle = isHoldingsMode
    ? t("activity:import.page.titleHoldings")
    : isTransactionImport
      ? t("activity:import.page.titleTransactions")
      : t("activity:import.page.titleActivities");

  if (selectedAccount && !isCsvImportAllowed) {
    return (
      <Page>
        <PageHeader heading={pageTitle} onBack={goBack} />
        <PageContent>
          <div className="mx-auto max-w-3xl space-y-4 py-6">
            <AlertFeedback variant="warning" title={t("activity:import.page.csvDisabledTitle")}>
              {t("activity:import.page.csvDisabledDescription")}
            </AlertFeedback>
            <Button variant="outline" onClick={() => navigate(`/account/${selectedAccount.id}`)}>
              {t("activity:import.page.goToAccount")}
            </Button>
          </div>
        </PageContent>
      </Page>
    );
  }

  return (
    <Page>
      <PageHeader
        heading={pageTitle}
        onBack={isMobile || isPhone ? handleHeaderBack : undefined}
        actions={
          <div className="flex items-center gap-2">
            <ImportHelpPopover
              defaultTab={isHoldingsMode ? "holdings" : "activities"}
              transactionImport={isTransactionImport}
            />
            {/* Phones leave through the header's Back, which asks when work would be lost */}
            {!isMobile && !isPhone && (
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelClick}
                className="hidden sm:flex"
              >
                <Icons.X className="me-2 h-4 w-4" />
                {t("activity:import.toolbar.cancel")}
              </Button>
            )}
          </div>
        }
      />

      <PageContent withPadding={false}>
        <ErrorBoundary fallbackTitle={t("activity:import.page.somethingWentWrong")}>
          <ReviewFocusContext.Provider value={reviewFocus}>
            {isPhone ? (
              // Phones: the step in the page's own scroll, no card around it.
              <div className="px-4 pt-1 pb-6" data-testid="import-wizard-phone">
                <div ref={stepTopRef} />
                {state.step !== "result" && (
                  <PhoneStepProgress
                    steps={steps}
                    currentStep={state.step}
                    trailing={
                      state.parsedRows.length > 0
                        ? t("activity:import.phone.rows", { count: state.parsedRows.length })
                        : undefined
                    }
                  />
                )}
                <motion.div
                  key={state.step}
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  transition={{ duration: 0.2 }}
                >
                  <CurrentStepComponent fieldMappings={fieldMappings} />
                </motion.div>
                {showNavigation && (
                  <PhoneStepBar
                    caption={phoneCaption}
                    primaryLabel={phoneNextLabel ?? getNextLabel()}
                    onPrimary={handleNext}
                    primaryDisabled={!canGoNext}
                    isLoading={isNextLoading || isHoldingsValidationLoading}
                    loadingLabel={
                      isHoldingsValidationLoading
                        ? t("activity:import.holdings.validating")
                        : t("activity:import.toolbar.processing")
                    }
                  />
                )}
              </div>
            ) : (
              <div className="px-2 pt-2 pb-6 sm:px-4 sm:pt-4 md:px-6 md:pt-6">
                <Card className="flex max-h-[calc(100dvh-9rem)] w-full flex-col overflow-hidden">
                  {/* Step indicator — hidden on result step */}
                  {state.step !== "result" && (
                    <CardHeader className="shrink-0 border-b px-3 py-3 sm:px-6 sm:py-4">
                      <WizardStepIndicator steps={steps} currentStep={state.step} />
                    </CardHeader>
                  )}

                  {/* Step content — scrollable */}
                  <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
                    <div ref={stepTopRef} />
                    <AnimatePresence mode="wait">
                      <motion.div
                        key={state.step}
                        initial={{ opacity: 0, x: 20 }}
                        animate={{ opacity: 1, x: 0 }}
                        exit={{ opacity: 0, x: -20 }}
                        transition={{ duration: 0.3 }}
                        className={cn(
                          "p-3 sm:p-6",
                          // The mapping step fits its previews to the space left in the step area
                          CurrentStepComponent === MappingStepUnified &&
                            "flex min-h-0 flex-1 flex-col",
                        )}
                      >
                        <CurrentStepComponent fieldMappings={fieldMappings} />
                      </motion.div>
                    </AnimatePresence>
                  </div>

                  {/* Navigation buttons — always visible */}
                  {showNavigation && (
                    <div className="shrink-0 px-3 pb-3 sm:px-6 sm:pb-6">
                      <StepNavigation
                        onNext={handleNext}
                        onBack={handleBack}
                        canGoBack={canGoBack}
                        canGoNext={canGoNext}
                        nextLabel={getNextLabel()}
                        nextLoadingLabel={
                          isHoldingsValidationLoading
                            ? t("activity:import.holdings.validating")
                            : undefined
                        }
                        isNextLoading={isNextLoading || isHoldingsValidationLoading}
                      />
                    </div>
                  )}
                </Card>
              </div>
            )}
          </ReviewFocusContext.Provider>
        </ErrorBoundary>
      </PageContent>

      {/* Cancel confirmation dialog */}
      <CancelConfirmationDialog
        open={showCancelDialog}
        onOpenChange={setShowCancelDialog}
        onConfirm={handleConfirmCancel}
      />
    </Page>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Error Boundary
// ─────────────────────────────────────────────────────────────────────────────

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
}

class ErrorBoundary extends React.Component<
  { children: React.ReactNode; fallbackTitle: string },
  ErrorBoundaryState
> {
  override state: ErrorBoundaryState = { hasError: false, error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { hasError: true, error };
  }

  override componentDidCatch(error: Error, errorInfo: React.ErrorInfo) {
    logger.error(`Caught error: ${error}, info: ${errorInfo.componentStack}`);
  }

  override render() {
    if (this.state.hasError) {
      return <AlertFeedback variant="error" title={this.props.fallbackTitle} />;
    }

    return this.props.children;
  }
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Export
// ─────────────────────────────────────────────────────────────────────────────

export function ActivityImportPageV2() {
  const [searchParams] = useSearchParams();
  const accountId = searchParams.get("account") || "";

  return (
    <ImportProvider initialAccountId={accountId}>
      <ImportWizardContent />
    </ImportProvider>
  );
}

export default ActivityImportPageV2;
