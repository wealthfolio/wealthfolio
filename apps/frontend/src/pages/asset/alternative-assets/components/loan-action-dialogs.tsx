import { loanErrorText } from "./loan-error-text";
import {
  AmountDisplay,
  Button,
  DatePickerInput,
  Icons,
  MoneyInput,
  useAmountFormatting,
  useDateFormatting,
  Spinner,
} from "@wealthfolio/ui";
import { Alert, AlertDescription } from "@wealthfolio/ui/components/ui/alert";
import { Sheet, SheetDescription, SheetTitle } from "@wealthfolio/ui/components/ui/sheet";
import {
  LoanSheetContent,
  LoanSheetHeader,
  LoanSheetBody,
  LoanSheetFooter,
} from "./loan-sheet-content";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { useEffectOnChange } from "@/hooks/use-effect-on-change";
import type { Quote } from "@/lib/types";
import { formatDateISO } from "@/lib/utils";
import { parseISO } from "date-fns";
import { LOAN_RATE_DECIMALS } from "../lib/loan-events";
import { loanCalculationRequest, useLoanPayments } from "../hooks/use-loan-calculation";
import { recalculateLoan } from "@/adapters";
import { useQuery } from "@tanstack/react-query";
import { QueryKeys } from "@/lib/query-keys";

interface CloseLoanDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSubmit: (date: Date) => Promise<void>;
  originationDate: Date | null;
  /** Today in the settings timezone, which the backend dates loan actions against. */
  today: string;
}

export function CloseLoanDialog({
  open,
  onOpenChange,
  onSubmit,
  originationDate,
  today,
}: CloseLoanDialogProps) {
  const { t } = useTranslation();
  const [date, setDate] = useState<Date>(() => parseISO(today));
  const [isSubmitting, setIsSubmitting] = useState(false);
  const isDateInvalid =
    !Number.isFinite(date.getTime()) ||
    (originationDate !== null && date < originationDate) ||
    formatDateISO(date) > today;

  useEffectOnChange(() => {
    if (open) setDate(parseISO(today));
    // Today as of opening: a new day while the sheet is open keeps the draft.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [open]);

  const handleSubmit = async () => {
    if (isSubmitting) return;
    setIsSubmitting(true);
    try {
      await onSubmit(date);
      setDate(parseISO(today));
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <LoanSheetContent>
        <LoanSheetHeader>
          <SheetTitle>{t("asset:loanActions.close_loan")}</SheetTitle>
          <SheetDescription>{t("asset:loanActions.close_loan_description")}</SheetDescription>
        </LoanSheetHeader>
        <LoanSheetBody>
          <div className="space-y-1.5">
            <Label>{t("asset:loanActions.closure_date")}</Label>
            <DatePickerInput
              aria-label={t("asset:loanActions.closure_date")}
              value={date}
              onChange={(d) => d && setDate(d)}
              disabled={isSubmitting}
            />
          </div>
          {isDateInvalid && (
            <p className="text-destructive text-sm" role="alert">
              {t("asset:loanActions.validation.closure_date_invalid")}
            </p>
          )}
        </LoanSheetBody>
        <LoanSheetFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={isSubmitting}>
            {t("common:cancel")}
          </Button>
          <Button
            variant="destructive"
            onClick={handleSubmit}
            disabled={isSubmitting || isDateInvalid}
          >
            {isSubmitting && <Spinner className="me-2 h-4 w-4" />}
            {t("asset:loanActions.confirm_close")}
          </Button>
        </LoanSheetFooter>
      </LoanSheetContent>
    </Sheet>
  );
}

interface RecalculateScheduleDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  currency: string;
  interestRate: number;
  endDate: Date | null;
  assetId: string;
  metadata: Record<string, unknown>;
  quoteHistory: Quote[];
  /** Today in the settings timezone, which the backend dates loan actions against. */
  today: string;
  onSubmit: (newRate: number, effectiveDate: Date) => Promise<void>;
}

export function RecalculateScheduleDialog({
  open,
  onOpenChange,
  currency,
  interestRate,
  endDate,
  assetId,
  metadata,
  quoteHistory,
  today,
  onSubmit,
}: RecalculateScheduleDialogProps) {
  const { t } = useTranslation();
  const dates = useDateFormatting();
  const [effectiveDate, setEffectiveDate] = useState(() => parseISO(today));
  const rateInputId = useId();
  const [newRate, setNewRate] = useState<string>(() => String(interestRate));
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffectOnChange(() => {
    if (open) {
      setNewRate(String(interestRate));
      setEffectiveDate(parseISO(today));
    }
    // Today as of opening: a new day while the sheet is open keeps the draft.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [interestRate, open]);

  const parsedRate = Number(newRate);
  const isRateInvalid =
    newRate === "" ||
    !Number.isFinite(parsedRate) ||
    parsedRate < 0 ||
    parsedRate > 100 ||
    formatDateISO(effectiveDate) > today;
  const payments = useLoanPayments(assetId, open);
  const request = {
    ...loanCalculationRequest(
      metadata,
      quoteHistory,
      formatDateISO(effectiveDate),
      payments.data ?? [],
    ),
    annualRate: parsedRate,
  };
  const {
    data: calculation,
    isFetching,
    isError: recalculationFailed,
  } = useQuery({
    queryKey: [QueryKeys.ASSET_DATA, assetId, "loan-recalculation", request],
    queryFn: () => recalculateLoan(request),
    // The preview needs the payments the backend will count when saving.
    enabled: open && !isRateInvalid && payments.isSuccess,
  });
  const isError = recalculationFailed || payments.isError;
  const remainingPayments = calculation?.remainingPayments ?? 0;
  const newPayment = calculation?.paymentAmount ?? null;
  const unavailable = (
    <span className="text-muted-foreground font-normal">{t("asset:loanOverview.unavailable")}</span>
  );
  const [submitError, setSubmitError] = useState(false);

  const handleSubmit = async () => {
    if (isSubmitting) return;
    setIsSubmitting(true);
    try {
      setSubmitError(false);
      await onSubmit(parsedRate, effectiveDate);
    } catch {
      setSubmitError(true);
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <LoanSheetContent>
        <LoanSheetHeader>
          <SheetTitle>{t("asset:loanActions.recalculate_schedule")}</SheetTitle>
          <SheetDescription>{t("asset:loanActions.recalculate_description")}</SheetDescription>
        </LoanSheetHeader>
        <LoanSheetBody>
          <div className="space-y-1.5">
            <Label>{t("asset:loanOverview.effective_date")}</Label>
            <DatePickerInput
              aria-label={t("asset:loanOverview.effective_date")}
              value={effectiveDate}
              onChange={(date) => date && setEffectiveDate(date)}
            />
          </div>
          <div className="bg-muted grid grid-cols-2 gap-x-4 gap-y-1 rounded-md px-3 py-2 text-sm">
            <span className="text-muted-foreground">
              {t("asset:loanActions.recalculate_current_balance")}
            </span>
            <span className="text-end font-medium">
              {calculation ? (
                <AmountDisplay value={calculation.currentBalance} currency={currency} />
              ) : (
                unavailable
              )}
            </span>
            <span className="text-muted-foreground">
              {t("asset:loanActions.remaining_payments")}
            </span>
            <span className="text-end font-medium">
              {calculation ? calculation.remainingPayments : unavailable}
            </span>
            {endDate && (
              <>
                <span className="text-muted-foreground">{t("asset:altContent.end_date")}</span>
                <span className="text-end font-medium">
                  {dates.formatCalendarDate(formatDateISO(endDate), {
                    month: "short",
                    year: "numeric",
                  })}
                </span>
              </>
            )}
          </div>
          <div className="space-y-1.5">
            <Label htmlFor={rateInputId}>{t("asset:loanActions.recalculate_new_rate")}</Label>
            <MoneyInput
              id={rateInputId}
              maxDecimalPlaces={LOAN_RATE_DECIMALS}
              value={newRate}
              onValueChange={(value) => setNewRate(value == null ? "" : String(value))}
              disabled={isSubmitting}
            />
          </div>
          {newPayment !== null && (
            <div className="bg-muted rounded-md px-3 py-2 text-sm">
              <span className="text-muted-foreground">{t("asset:valueHistory.payment")}: </span>
              <span className="font-medium">
                <AmountDisplay value={newPayment} currency={currency} />
              </span>
            </div>
          )}
          {(isRateInvalid || isError || submitError) && (
            <p className="text-destructive text-sm" role="alert">
              {t("asset:quickAdd.validation.invalid")}
            </p>
          )}
        </LoanSheetBody>
        <LoanSheetFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={isSubmitting}>
            {t("common:cancel")}
          </Button>
          <Button
            onClick={handleSubmit}
            disabled={
              isSubmitting ||
              isFetching ||
              !calculation ||
              remainingPayments <= 0 ||
              isRateInvalid ||
              newPayment === null ||
              newPayment <= 0
            }
          >
            {isSubmitting && <Spinner className="me-2 h-4 w-4" />}
            {t("asset:loanActions.recalculate_confirm")}
          </Button>
        </LoanSheetFooter>
      </LoanSheetContent>
    </Sheet>
  );
}

interface LoanBalanceEventDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mode: "balance_correction" | "extra_repayment";
  currentBalance: number;
  currency: string;
  /** Recorded balances, oldest first; corrections replace the same day's balance. */
  confirmations?: Quote[];
  /** The "Paid from" account an extra repayment is withdrawn from. */
  paidFrom?: string;
  /** Today in the settings timezone, which the backend dates loan actions against. */
  today: string;
  onSubmit: (date: Date, amount: number) => Promise<void>;
}

export function LoanBalanceEventDialog({
  open,
  onOpenChange,
  mode,
  currency,
  confirmations = [],
  paidFrom,
  today,
  onSubmit,
}: LoanBalanceEventDialogProps) {
  const { t } = useTranslation();
  const { formatAmount } = useAmountFormatting();
  const dates = useDateFormatting();
  const amountId = useId();
  const [amountTouched, setAmountTouched] = useState(false);
  const [dateTouched, setDateTouched] = useState(false);
  const [date, setDate] = useState<Date>(() => parseISO(today));
  // Empty until typed: a prefilled 0 put the caret before it, so "500" became 5000.
  const [amount, setAmount] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const isCorrection = mode === "balance_correction";
  const amountInvalid =
    amount == null || !Number.isFinite(amount) || amount < 0 || (!isCorrection && amount === 0);
  const dateInvalid = !Number.isFinite(date.getTime()) || formatDateISO(date) > today;
  const invalid = amountInvalid || dateInvalid;
  const showValidation = (amountTouched && amountInvalid) || (dateTouched && dateInvalid);
  // A recorded balance on or after the repayment date already sets the balance from then on.
  const overridingBalance =
    !isCorrection && !dateInvalid
      ? confirmations.find((quote) => quote.timestamp.slice(0, 10) >= formatDateISO(date))
      : undefined;
  const replacedBalance =
    isCorrection && !dateInvalid
      ? confirmations.find((quote) => quote.timestamp.slice(0, 10) === formatDateISO(date))
      : undefined;

  const warnedBalance = replacedBalance ?? overridingBalance;

  useEffectOnChange(() => {
    if (!open) return;
    setDate(parseISO(today));
    setAmount(null);
    setError(null);
    setAmountTouched(false);
    setDateTouched(false);
    // Today as of opening: a new day while the sheet is open keeps the draft.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [open, mode]);

  const handleSubmit = async () => {
    if (invalid || isSubmitting) return;
    setIsSubmitting(true);
    try {
      await onSubmit(date, amount);
      onOpenChange(false);
    } catch (error) {
      setError(loanErrorText(t, error, "asset:quickAdd.validation.invalid"));
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <LoanSheetContent>
        <LoanSheetHeader>
          <SheetTitle>
            {t(
              isCorrection
                ? "asset:loanActions.confirm_balance"
                : "asset:loanActions.extra_repayment",
            )}
          </SheetTitle>
          <SheetDescription>
            {t(
              isCorrection
                ? "asset:loanActions.balance_correction_description"
                : "asset:loanActions.extra_repayment_description",
            )}
          </SheetDescription>
        </LoanSheetHeader>
        <LoanSheetBody>
          <div className="space-y-1.5">
            <Label>{t("asset:loanOverview.effective_date")}</Label>
            <DatePickerInput
              aria-label={t("asset:loanOverview.effective_date")}
              value={date}
              onChange={(value) => {
                if (!value) return;
                setDate(value);
                setDateTouched(true);
                setError(null);
              }}
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor={amountId}>
              {t(
                isCorrection
                  ? "asset:loanActions.recalculate_current_balance"
                  : "asset:loanActions.repayment_amount",
              )}
            </Label>
            <MoneyInput
              id={amountId}
              value={amount}
              onValueChange={(value, isUserEdit) => {
                setAmount(value ?? null);
                if (isUserEdit) setError(null);
              }}
              onBlur={() => setAmountTouched(true)}
              aria-invalid={amountTouched && amountInvalid}
            />
          </div>
          {!isCorrection && paidFrom && (
            <p className="text-muted-foreground text-xs">
              {t("asset:loanPayments.recorded_as_withdrawal", { account: paidFrom })}
            </p>
          )}
          {warnedBalance && (
            <Alert variant="warning">
              <Icons.AlertTriangle className="h-4 w-4" />
              <AlertDescription className="text-sm">
                {t(
                  replacedBalance
                    ? "asset:loanActions.balance_replaces_confirmation"
                    : "asset:loanActions.repayment_before_confirmation",
                  {
                    amount: formatAmount(Math.abs(warnedBalance.close), currency),
                    date: dates.formatCalendarDate(warnedBalance.timestamp.slice(0, 10), {
                      day: "numeric",
                      month: "short",
                      year: "numeric",
                    }),
                  },
                )}
              </AlertDescription>
            </Alert>
          )}
          {error && (
            <p className="text-destructive text-sm" role="alert">
              {error}
            </p>
          )}
          {showValidation && !error && (
            <p className="text-destructive text-sm" role="alert">
              {t("asset:quickAdd.validation.invalid")}
            </p>
          )}
        </LoanSheetBody>
        <LoanSheetFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={isSubmitting}>
            {t("common:cancel")}
          </Button>
          <Button onClick={handleSubmit} disabled={invalid || isSubmitting}>
            {isSubmitting && <Spinner className="me-2 h-4 w-4" />}
            {t(
              isCorrection
                ? "asset:loanActions.confirm_balance"
                : "asset:loanActions.confirm_extra_repayment",
            )}
          </Button>
        </LoanSheetFooter>
      </LoanSheetContent>
    </Sheet>
  );
}
