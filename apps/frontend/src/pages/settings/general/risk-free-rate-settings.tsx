import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import {
  normalizeLocalizedDigits,
  parseLocalizedDecimalString,
  RadioGroup,
  RadioGroupItem,
  resolveFormattingLocale,
  useLocalizationSettings,
  useNumericDraft,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@wealthfolio/ui/components/ui/card";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";

type RiskFreeSource = "none" | "fixed";

const SOURCES: RiskFreeSource[] = ["none", "fixed"];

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

/** The yearly rate Sharpe and Sortino measure returns above, for cash in the base currency. */
export function RiskFreeRateSettings() {
  const { t } = useTranslation();
  const { settings, updateSettings } = useSettingsContext();
  const { locale } = useLocalizationSettings();
  const saved = settings?.riskFreeRatePercent ?? "";
  // The field follows the saved rate, and the number format, until it is
  // edited. A rate being typed is the app's usual number draft: a change of
  // format rewrites it in the new one, and a rate saved elsewhere leaves it.
  const rate = useNumericDraft(saved ? Number(saved) : undefined, {
    onEnter: () => void save(),
    onEscape: () => {
      setTyped(null);
      setInvalid(false);
    },
  });
  // The rate as last typed, in the number format it was typed in, until it is
  // saved or Escape drops it.
  const [typed, setTyped] = useState<{ text: string; locale: string } | null>(null);
  const [chosenSource, setChosenSource] = useState<RiskFreeSource | null>(null);
  // A fixed rate being typed stays shown, even if the rate is cleared elsewhere.
  const source = chosenSource ?? (saved || typed ? "fixed" : "none");
  // Text its own number format refused ($6.5, or 7,25 in US format) stays as
  // typed through a change of format, rather than shown as a rate the new
  // format would read, until it is edited.
  const shownText =
    typed && typed.locale !== locale && ratePercentFromText(typed.text, typed.locale) === undefined
      ? typed.text
      : rate.inputProps.value;
  const [invalid, setInvalid] = useState(false);
  const [saving, setSaving] = useState(false);
  // A second Save while one is on its way is ignored, even within one event.
  const savingRef = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const inputId = useId();
  const errorId = useId();

  async function save() {
    if (savingRef.current) return;
    // An empty rate removes it.
    let percent: string | undefined = "";
    if (source === "fixed") {
      // The shown text, read exactly. After a change of number format, the
      // text as typed must also read as the same rate in the format it was
      // typed in, so nothing the old format refused (7,25 in US format, $6.5)
      // is saved because the new one reads it.
      percent = ratePercentFromText(shownText, locale);
      if (typed && ratePercentFromText(typed.text, typed.locale) !== percent) {
        percent = undefined;
      }
      if (percent === undefined) {
        setInvalid(true);
        inputRef.current?.focus();
        return;
      }
    }
    savingRef.current = true;
    setSaving(true);
    try {
      await updateSettings({ riskFreeRatePercent: percent });
    } catch {
      // The settings mutation already reports the failure; the draft stays.
      return;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
    // Saved: the field shows the saved rate again. The controls were locked
    // while it saved, so nothing typed since is lost.
    rate.reset();
    setTyped(null);
    setChosenSource(null);
  }

  const sourceLabel = (option: RiskFreeSource) =>
    option === "none" ? t("settings:risk_free_rate_none") : t("settings:risk_free_rate_fixed");
  const sourceDescription = (option: RiskFreeSource) =>
    option === "none"
      ? t("settings:risk_free_rate_none_description")
      : t("settings:risk_free_rate_fixed_description");

  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-lg">{t("settings:risk_free_rate_title")}</CardTitle>
        <CardDescription>
          {t("settings:risk_free_rate_description", { currency: settings?.baseCurrency ?? "" })}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-6">
        <RadioGroup
          value={source}
          onValueChange={(value) => {
            setChosenSource(value as RiskFreeSource);
            setInvalid(false);
          }}
          aria-label={t("settings:risk_free_rate_title")}
          disabled={saving}
          className="grid gap-3 sm:grid-cols-2"
        >
          {SOURCES.map((option) => (
            <label
              key={option}
              data-testid={`risk-free-rate-${option}`}
              className={cn(
                "hover:bg-accent/50 bg-card dark:bg-muted/20 dark:hover:bg-muted/30 relative flex cursor-pointer gap-3 rounded-xl border p-4 transition-colors",
                source === option
                  ? "border-primary bg-primary/5 dark:border-foreground/60 dark:bg-secondary/30"
                  : "border-border",
              )}
            >
              <RadioGroupItem value={option} className="mt-0.5" />
              <div className="flex flex-col gap-0.5">
                <span className="text-sm font-medium">{sourceLabel(option)}</span>
                <span className="text-muted-foreground text-xs">{sourceDescription(option)}</span>
              </div>
            </label>
          ))}
        </RadioGroup>
        {source === "fixed" && (
          <div className="grid w-[min(100%,12rem)] grid-cols-1 content-start gap-2">
            <Label htmlFor={inputId} className={cn(invalid && "text-destructive")}>
              {t("settings:risk_free_rate_label")}
            </Label>
            <div className="relative">
              <Input
                id={inputId}
                ref={inputRef}
                value={shownText}
                // Read-only, not disabled, while it saves, so it keeps focus;
                // Enter and Escape wait for the save.
                readOnly={saving}
                onKeyDown={saving ? undefined : rate.inputProps.onKeyDown}
                onChange={(event) => {
                  rate.inputProps.onChange(event);
                  setTyped({ text: event.currentTarget.value, locale });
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
                {t("settings:risk_free_rate_error")}
              </p>
            )}
          </div>
        )}
        <Button type="button" onClick={() => void save()} disabled={saving}>
          {t("settings:risk_free_rate_save")}
        </Button>
      </CardContent>
    </Card>
  );
}
