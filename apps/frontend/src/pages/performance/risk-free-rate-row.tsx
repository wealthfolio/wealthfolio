import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";

import { useIsSavingSettings } from "@/hooks/use-settings-mutation";
import { useSettingsContext } from "@/lib/settings-provider";
import type { PerformanceRisk } from "@/lib/types";
import { cn, normalizeCurrency } from "@/lib/utils";
import { useAssets } from "@/pages/asset/hooks/use-assets";
import {
  Button,
  Input,
  isKeyboardEventComposing,
  Label,
  normalizeLocalizedDigits,
  parseLocalizedDecimalString,
  RadioGroup,
  RadioGroupItem,
  resolveFormattingLocale,
  useLocalizationSettings,
  useNumberFormatting,
  useNumericDraft,
} from "@wealthfolio/ui";

const SOURCES = ["none", "fixed", "security"] as const;
type RiskFreeSource = (typeof SOURCES)[number];

/**
 * The rate as the server saves it, in percent: above -100%, which has no log
 * return, at most 1000%, with at most two decimals once trailing zeros are
 * dropped. Read from the exact text in the user's number format, so nothing is
 * rounded into range. Plain decimals only, as the server takes them: no
 * exponent, and no currency, which the number parser would otherwise drop.
 */
export function ratePercentFromText(text: string, locale: string): string | undefined {
  const resolved = locale && locale !== "system" ? locale : resolveFormattingLocale(locale);
  // Some digits (Han 一) are letters: check what they stand for.
  if (/\p{L}|\p{Sc}/u.test(normalizeLocalizedDigits(text.normalize("NFKC"), resolved))) {
    return undefined;
  }
  const decimal = parseLocalizedDecimalString(text, resolved);
  const parts = decimal === undefined ? null : /^(-?)(\d*)(?:\.(\d*))?$/.exec(decimal);
  if (!parts) return undefined;
  const [, sign = "", whole = "", fraction = ""] = parts;
  const decimals = fraction.replace(/0+$/, "");
  if (decimals.length > 2) return undefined;
  const integer = whole.replace(/^0+(?=\d)/, "") || "0";
  const magnitude = decimals ? `${integer}.${decimals}` : integer;
  const percent = magnitude === "0" ? "0" : sign + magnitude;
  const rate = Number(percent);
  return rate > -100 && rate <= 1000 ? percent : undefined;
}

export function useRiskFreeAssetName(id?: string | null, measuredName?: string) {
  const { t } = useTranslation();
  const { assets } = useAssets(!!id && !measuredName);
  const asset = id ? assets.find((asset) => asset.id === id) : undefined;
  return measuredName || asset?.name || asset?.displayCode || t("performance:risk.rate.security");
}

/** The risk-free source and its rate, with an in-place editor shared across lines. */
export function RiskFreeRateRow({ risk }: { risk?: PerformanceRisk }) {
  const { t } = useTranslation();
  const { formatPercent } = useNumberFormatting();
  const { settings } = useSettingsContext();
  const [editing, setEditing] = useState(false);
  // Focus goes back to Edit when the editor closes.
  const returnFocus = useRef(false);
  const titleId = useId();
  const saved = settings?.riskFreeRatePercent ?? "";
  const savedAsset = settings?.riskFreeAssetId;
  const currency = settings?.baseCurrency ?? "";
  const measuredAsset = risk?.riskFreeAsset?.id === savedAsset ? risk?.riskFreeAsset : null;
  const name = useRiskFreeAssetName(savedAsset, measuredAsset?.name);
  // The rate as saved, to the decimals it was saved with: 6.5%, or 0% for none.
  const shown = formatPercent(saved ? Number(saved) / 100 : 0, {
    digits: saved.split(".")[1]?.length ?? 0,
  });

  return (
    <div
      role="group"
      aria-labelledby={titleId}
      className="bg-muted/40 border-border/60 mt-4 rounded-lg border px-3 py-2.5"
    >
      {editing ? (
        <RiskFreeRateEditor
          titleId={titleId}
          currency={currency}
          onClose={() => {
            returnFocus.current = true;
            setEditing(false);
          }}
        />
      ) : (
        <div className="flex items-center justify-between gap-3">
          <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-sm">
            <span id={titleId} className="font-medium">
              {t("performance:risk.rate.title")}
            </span>
            <span className="text-muted-foreground tabular-nums">
              {savedAsset
                ? measuredAsset && risk?.riskFreeRate != null
                  ? t("performance:risk.rate.security_summary", {
                      name,
                      rate: formatPercent(Number(risk.riskFreeRate)),
                    })
                  : name
                : t("performance:risk.rate.summary", { rate: shown, currency })}
            </span>
          </div>
          <Button
            ref={(button: HTMLButtonElement | null) => {
              if (button && returnFocus.current) {
                returnFocus.current = false;
                button.focus();
              }
            }}
            type="button"
            variant="outline"
            size="sm"
            className="shrink-0"
            onClick={() => setEditing(true)}
          >
            {t("common:edit")}
          </Button>
        </div>
      )}
    </div>
  );
}

function focusChoice(group: HTMLElement | null) {
  group?.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]')?.focus();
}

/** The same source applies to every line; Cancel or Escape leaves it as it was. */
function RiskFreeRateEditor({
  titleId,
  currency,
  onClose,
}: {
  titleId: string;
  currency: string;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { settings, updateSettings } = useSettingsContext();
  const { locale } = useLocalizationSettings();
  const saved = settings?.riskFreeRatePercent ?? "";
  const savedAsset = settings?.riskFreeAssetId ?? "";
  // The choice follows the rate saved until one is made here.
  const [chosenSource, setChosenSource] = useState<RiskFreeSource | null>(null);
  const source = chosenSource ?? (savedAsset ? "security" : saved ? "fixed" : "none");
  const [chosenAsset, setChosenAsset] = useState<string | null>(null);
  const {
    assets,
    isLoading: assetsLoading,
    isError: assetsError,
  } = useAssets(source === "security");
  const eligible = assets.filter(
    (asset) =>
      asset.kind === "INVESTMENT" &&
      normalizeCurrency(asset.quoteCcy) === normalizeCurrency(currency),
  );
  const selected = chosenAsset ?? savedAsset;
  const selectedIsEligible = eligible.some(({ id }) => id === selected);
  const canSaveAsset = !assetsLoading && !assetsError && selectedIsEligible;
  const rate = useNumericDraft(saved ? Number(saved) : undefined, {
    onEnter: () => void save(),
  });
  const [invalid, setInvalid] = useState(false);
  const [saving, setSaving] = useState(false);
  // A second Save while one is on its way is ignored, even within one event.
  const savingRef = useRef(false);
  // A save still on its way when the sheet closed went with that editor: this
  // one waits for it, so the rate chosen last is the one kept.
  const settingsSaving = useIsSavingSettings();
  const locked = saving || settingsSaving;
  const groupRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const inputId = useId();
  const errorId = useId();

  // Opened from Edit: focus the rate, or the choice when there is none.
  useEffect(() => {
    if (inputRef.current) inputRef.current.focus();
    else focusChoice(groupRef.current);
  }, []);
  // A save still on its way can remove the field while it has focus: focus
  // then moves to the choice. Checked as the field goes, still in the page.
  const fieldLeftWithFocus = useRef(false);
  const fieldRef = useCallback((input: HTMLInputElement | null) => {
    inputRef.current = input;
    // Attached again, as Strict Mode does after its trial cleanup: still here.
    fieldLeftWithFocus.current = false;
    return () => {
      inputRef.current = null;
      fieldLeftWithFocus.current = input !== null && document.activeElement === input;
    };
  }, []);
  useEffect(() => {
    if (!fieldLeftWithFocus.current) return;
    fieldLeftWithFocus.current = false;
    focusChoice(groupRef.current);
  }, [source]);

  async function save() {
    if (savingRef.current || settingsSaving) return;
    if (source === "security" && !canSaveAsset) return;
    // The text shown, read exactly; an empty rate removes it.
    const percent = source === "fixed" ? ratePercentFromText(rate.inputProps.value, locale) : "";
    if (percent === undefined) {
      setInvalid(true);
      inputRef.current?.focus();
      return;
    }
    if (source === "security" ? selected === savedAsset : !savedAsset && percent === saved) {
      onClose();
      return;
    }
    savingRef.current = true;
    setSaving(true);
    try {
      await updateSettings(
        source === "security" ? { riskFreeAssetId: selected } : { riskFreeRatePercent: percent },
      );
    } catch {
      // The settings mutation already reports the failure; the rate stays as typed.
      return;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
    onClose();
  }

  // Escape closes the editor, not the sheet it is in; it waits for a save,
  // and leaves an input method's own Escape to it.
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    if (!saving && !isKeyboardEventComposing(event.nativeEvent)) onClose();
  };

  return (
    <div className="space-y-3" onKeyDown={onKeyDown}>
      <div>
        <div id={titleId} className="text-sm font-medium">
          {t("performance:risk.rate.title")}
        </div>
        <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
          {t("performance:risk.rate.description", { currency })}
        </p>
      </div>
      <RadioGroup
        ref={groupRef}
        value={source}
        onValueChange={(value) => {
          setChosenSource(value as RiskFreeSource);
          setInvalid(false);
        }}
        aria-labelledby={titleId}
        disabled={locked}
        className="gap-2.5"
      >
        {SOURCES.map((option) => (
          <label key={option} className="flex cursor-pointer items-start gap-2.5">
            <RadioGroupItem value={option} className="mt-0.5" />
            <span className="flex min-w-0 flex-col gap-0.5">
              <span className="text-sm">{t(`performance:risk.rate.${option}`)}</span>
              <span className="text-muted-foreground text-xs">
                {t(`performance:risk.rate.${option}_description`)}
              </span>
            </span>
          </label>
        ))}
      </RadioGroup>
      {source === "fixed" && (
        <div className="grid w-[min(100%,12rem)] grid-cols-1 content-start gap-2">
          <Label htmlFor={inputId} className={cn(invalid && "text-destructive")}>
            {t("performance:risk.rate.label")}
          </Label>
          <div className="relative">
            <Input
              id={inputId}
              ref={fieldRef}
              value={rate.inputProps.value}
              // Read-only, not disabled, while it saves, so it keeps focus;
              // Enter and Escape wait for the save.
              readOnly={locked}
              onKeyDown={locked ? undefined : rate.inputProps.onKeyDown}
              onChange={(event) => {
                rate.inputProps.onChange(event);
                setInvalid(false);
              }}
              inputMode="decimal"
              placeholder="0"
              aria-invalid={invalid}
              aria-describedby={invalid ? errorId : undefined}
              className="pe-8"
            />
            {/* The label names the unit for screen readers. */}
            <span
              aria-hidden
              className="text-muted-foreground pointer-events-none absolute end-3 top-1/2 -translate-y-1/2 text-sm"
            >
              %
            </span>
          </div>
          {invalid && (
            <p id={errorId} className="text-destructive text-xs font-light">
              {t("performance:risk.rate.error")}
            </p>
          )}
        </div>
      )}
      {source === "security" && (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{t("performance:risk.rate.security_select")}</Label>
          <select
            id={inputId}
            className="border-input bg-background focus-visible:ring-ring min-h-9 w-full rounded-md border px-3 text-sm focus-visible:ring-2 disabled:opacity-50"
            value={selectedIsEligible ? selected : ""}
            disabled={locked || assetsLoading || assetsError}
            onChange={(event) => setChosenAsset(event.target.value)}
          >
            <option value="">{t(assetsLoading ? "common:loading" : "common:select")}</option>
            {eligible.map((asset) => (
              <option key={asset.id} value={asset.id}>
                {asset.name && asset.displayCode
                  ? `${asset.name} (${asset.displayCode})`
                  : asset.name || asset.displayCode || asset.id}
              </option>
            ))}
          </select>
          {assetsError && (
            <p role="alert" className="text-destructive text-xs">
              {t("performance:risk.rate.security_load_error")}
            </p>
          )}
        </div>
      )}
      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" size="sm" onClick={onClose} disabled={saving}>
          {t("common:cancel")}
        </Button>
        <Button
          type="button"
          size="sm"
          onClick={() => void save()}
          disabled={locked || (source === "security" && !canSaveAsset)}
        >
          {t("common:save")}
        </Button>
      </div>
    </div>
  );
}
