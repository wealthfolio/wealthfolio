import { MoneyInput, useNumericDraft } from "@wealthfolio/ui";
import type { ReactNode } from "react";
import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

export function sliderMaxFor(value: number, baseMax: number, increment: number) {
  const valueInclusiveMax = Math.ceil((value + increment) / increment) * increment;
  return Math.max(baseMax, valueInclusiveMax);
}

export function rateSliderMaxFor(
  value: number,
  baseMax: number,
  increment: number,
  inputMax: number,
) {
  if (value <= baseMax) return baseMax;
  return Math.min(inputMax, Math.ceil(value / increment) * increment + increment);
}

interface GoalLeverRowProps {
  label: ReactNode;
  hint?: string;
  kind?: "money" | "number";
  value: number;
  onChange: (value: number) => void;
  /** For an optional value: goes back to the inherited one when the field is cleared. */
  onReset?: () => void;
  /** Shows a reset button while the value overrides the inherited one. */
  canReset?: boolean;
  min: number;
  max: number;
  inputMax?: number;
  step: number;
  prefix?: string;
  suffix?: string;
  format: (value: number) => string;
  warning?: ReactNode;
  inputWidthClassName?: string;
}

export function GoalLeverRow({
  label,
  hint,
  kind = "number",
  value,
  onChange,
  onReset,
  canReset = false,
  min,
  max,
  inputMax,
  step,
  prefix,
  suffix,
  format,
  warning,
  inputWidthClassName,
}: GoalLeverRowProps) {
  const { t } = useTranslation();
  const labelId = useId();
  const resetId = useId();
  const inputScale = suffix === "%" ? 100 : 1;
  // Money fields have no natural hard cap (currencies vary by orders of
  // magnitude, e.g. IDR vs USD), so typed amounts stay unclamped unless the
  // caller passes an explicit inputMax. The slider itself stays bounded to a
  // practical, value-relative range via `max`.
  const inputUpperBound = inputMax ?? (kind === "money" ? Number.MAX_SAFE_INTEGER : max);
  // Sliders use a practical range; text inputs can allow a higher hard cap.
  const sliderUpperBound = Math.min(max, inputUpperBound);
  const clampedValue = Math.min(sliderUpperBound, Math.max(min, value));
  const pct = sliderUpperBound > min ? ((clampedValue - min) / (sliderUpperBound - min)) * 100 : 0;
  const clampSliderValue = (next: number) => Math.min(sliderUpperBound, Math.max(min, next));
  const clampMoneyInputValue = (next: number | undefined) =>
    Math.min(inputUpperBound, Math.max(min, next ?? 0));
  const clampInputValue = (next: number) =>
    Math.min(inputUpperBound * inputScale, Math.max(min * inputScale, next)) / inputScale;
  // Focused drafts are intentionally local until commit/cancel so previews do not overwrite typing.
  const [moneyDraftValue, setMoneyDraftValue] = useState<number | undefined>(undefined);
  const [moneyInputFocused, setMoneyInputFocused] = useState(false);
  const skipNextMoneyCommitRef = useRef(false);
  const moneyEditedRef = useRef(false);
  const numberDraft = useNumericDraft(value * inputScale, {
    acceptPercent: suffix === "%",
    decimalAliases: true,
    formatValue: (displayValue) => format(displayValue / inputScale),
  });

  const commitMoneyDraftValue = () => {
    if (skipNextMoneyCommitRef.current) {
      skipNextMoneyCommitRef.current = false;
      setMoneyInputFocused(false);
      return;
    }
    if (!moneyInputFocused) return;

    setMoneyInputFocused(false);
    // Tabbing through shows the current value, it doesn't set it.
    if (!moneyEditedRef.current) return;
    if (moneyDraftValue === undefined && onReset) {
      onReset();
      return;
    }
    const next = clampMoneyInputValue(moneyDraftValue);
    onChange(next);
    setMoneyDraftValue(next);
  };

  const commitDraftValue = () => {
    const result = numberDraft.commit();
    if (result.status === "valid") onChange(clampInputValue(result.value));
    if (result.status === "empty") onReset?.();
  };

  return (
    <div className="py-4 first:pt-1 last:pb-1">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div id={labelId} className="text-foreground text-sm leading-tight font-semibold">
            {label}
          </div>
          {hint && <div className="text-muted-foreground mt-1 text-xs leading-tight">{hint}</div>}
          {onReset && canReset && (
            <button
              type="button"
              id={resetId}
              aria-labelledby={`${resetId} ${labelId}`}
              onClick={onReset}
              className="text-muted-foreground hover:text-foreground mt-1 text-xs underline underline-offset-2 transition-colors"
            >
              {t("common:reset")}
            </button>
          )}
        </div>
        <div
          className={`bg-muted/70 flex h-8 items-center gap-1 rounded-md border px-2.5 ${
            inputWidthClassName ?? (kind === "money" ? "w-44" : "w-32")
          }`}
          onFocus={
            kind === "money"
              ? () => {
                  moneyEditedRef.current = false;
                  setMoneyInputFocused(true);
                  setMoneyDraftValue(value);
                }
              : undefined
          }
          onBlur={kind === "money" ? commitMoneyDraftValue : undefined}
        >
          {prefix && <span className="text-muted-foreground text-xs tabular-nums">{prefix}</span>}
          {kind === "money" ? (
            <MoneyInput
              aria-labelledby={labelId}
              value={moneyInputFocused ? moneyDraftValue : value}
              onValueChange={(next, isUserEdit) => {
                if (isUserEdit) moneyEditedRef.current = true;
                setMoneyDraftValue(next);
              }}
              thousandSeparator
              maxDecimalPlaces={0}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.currentTarget.blur();
                }
                if (event.key === "Escape") {
                  skipNextMoneyCommitRef.current = true;
                  setMoneyDraftValue(value);
                  event.currentTarget.blur();
                }
              }}
              className="text-foreground dark:bg-input/0 h-auto min-w-0 flex-1 rounded-none border-0 bg-transparent p-0 text-end text-sm tabular-nums shadow-none ring-0 outline-none focus-visible:outline-none"
            />
          ) : (
            <input
              type="text"
              aria-labelledby={labelId}
              inputMode={suffix === "%" ? "decimal" : "numeric"}
              {...numberDraft.inputProps}
              onBlur={commitDraftValue}
              className="text-foreground w-full min-w-0 bg-transparent text-end text-sm tabular-nums outline-none"
            />
          )}
          {suffix && <span className="text-muted-foreground text-xs tabular-nums">{suffix}</span>}
        </div>
      </div>
      <input
        type="range"
        aria-labelledby={labelId}
        value={clampedValue}
        min={min}
        max={sliderUpperBound}
        step={step}
        onChange={(event) => onChange(clampSliderValue(parseFloat(event.target.value)))}
        className="lever-slider mt-3 w-full"
        style={{ ["--lever-pct" as string]: `${pct}%` }}
      />
      {warning && (
        <p className="bg-warning-subtle text-warning-subtle-foreground mt-2 rounded-md px-2.5 py-1.5 text-xs leading-snug">
          {warning}
        </p>
      )}
    </div>
  );
}
