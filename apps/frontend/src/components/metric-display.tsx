import { cn } from "@/lib/utils";
import { GainAmount, GainPercent, isShortenedPercent, useNumberFormatting } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@wealthfolio/ui/components/ui/tooltip";
import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

// Stable translation keys for metric explanations; resolve in the rendering locale.
export const TIME_WEIGHTED_RETURN_INFO_KEY = "performance:metric_info.time_weighted_return";
export const MONEY_WEIGHTED_RETURN_INFO_KEY = "performance:metric_info.money_weighted_return";
export const SIMPLE_RETURN_INFO_KEY = "performance:metric_info.simple_return";
export const RETURN_ON_COST_INFO_KEY = "performance:metric_info.return_on_cost";
export const PRICE_RETURN_INFO_KEY = "performance:metric_info.price_return";
export const VOLATILITY_INFO_KEY = "performance:metric_info.volatility";
export const MAX_DRAWDOWN_INFO_KEY = "performance:metric_info.max_drawdown";
export const ANNUALIZED_RETURN_INFO_KEY = "performance:metric_info.annualized_return";

// Holdings mode specific info texts.
export const HOLDINGS_MODE_VOLATILITY_INFO_KEY = "performance:metric_info.holdings_volatility";
export const HOLDINGS_MODE_MAX_DRAWDOWN_INFO_KEY = "performance:metric_info.holdings_max_drawdown";

export interface MetricDisplayProps {
  label: string;
  value?: number; // Made optional as performance-page might only need label and info
  infoText: string;
  annualizedValue?: number | null;
  secondaryValue?: number | null;
  secondaryValueLabel?: string;
  isPercentage?: boolean;
  currency?: string;
  className?: string;
  valueClassName?: string; // Added to allow custom styling for the value itself
  labelComponent?: React.ReactNode; // Allow passing a full component for label + info
  emptyReason?: string;
  tone?: "gain" | "neutral";
  /** Makes the whole tile open a details panel; the info button stays on every screen size. */
  onOpenDetails?: () => void;
}

/** Every digit of a percentage the tile shortens, above its explanation; nothing otherwise. */
export function FullPercentLine({ value }: { value?: number | null }) {
  if (value == null || !isShortenedPercent(value)) return null;
  return <GainPercent value={value} full className="mb-2 block text-start wrap-anywhere" />;
}

export const MetricDisplay: React.FC<MetricDisplayProps> = ({
  label,
  value,
  infoText,
  annualizedValue,
  secondaryValue,
  secondaryValueLabel,
  isPercentage = true,
  currency = "USD",
  className,
  valueClassName,
  labelComponent,
  emptyReason,
  tone = "gain",
  onOpenDetails,
}) => {
  const formatting = useNumberFormatting();
  const { t } = useTranslation();
  const [mobilePopoverOpen, setMobilePopoverOpen] = useState(false);

  const displayValue =
    value === undefined ? (
      <span className={cn("text-muted-foreground text-base font-medium", valueClassName)}>
        {t("performance:not_available")}
      </span>
    ) : isPercentage && tone === "neutral" ? (
      <span className={cn("text-foreground text-base font-medium", valueClassName)}>
        {formatting.formatPercent(value)}
      </span>
    ) : isPercentage ? (
      <GainPercent
        value={value}
        animated={true}
        showSign={isPercentage}
        className={cn("text-base font-medium", !isPercentage && "text-foreground", valueClassName)}
      />
    ) : (
      <GainAmount
        value={value}
        currency={currency}
        displayCurrency={false}
        className={cn("text-base font-medium", valueClassName)}
      />
    );

  const explanation = (
    <>
      {isPercentage && <FullPercentLine value={value} />}
      {infoText}
    </>
  );

  const labelContent = labelComponent ?? (
    <>
      <div className="text-muted-foreground flex w-full items-center justify-center text-xs">
        {/* A word wider than a narrow tile breaks rather than being cut off. */}
        <span className="min-w-0 text-center wrap-break-word">{label}</span>
        {onOpenDetails && (
          <Icons.ChevronRight
            aria-hidden
            className="text-muted-foreground/60 group-hover:text-muted-foreground ms-0.5 h-3 w-3 shrink-0 rtl:rotate-180"
          />
        )}
      </div>
      <Popover>
        <PopoverTrigger
          render={
            <Button
              variant="ghost"
              size={onOpenDetails ? "icon-xs" : "icon"}
              className={cn(
                "text-muted-foreground hover:text-foreground absolute end-2 top-2 h-4 w-4 rounded-full p-0",
                // Above the tile's details button. It stays 16px on touch; the
                // variant's ::after, grown to 46px here, is the tap area.
                onOpenDetails
                  ? "z-20 inline-flex max-lg:size-4 max-lg:after:-inset-[0.9375rem] pointer-coarse:size-4 pointer-coarse:after:-inset-[0.9375rem]"
                  : "hidden md:inline-flex",
              )}
            />
          }
        >
          <Icons.Info className="h-3 w-3" />
          <span className="sr-only">{t("common:component.more_info_about", { label })}</span>
        </PopoverTrigger>
        <PopoverContent className="w-60 text-xs" side="top" align="end">
          {explanation}
        </PopoverContent>
      </Popover>
    </>
  );

  const formatTooltipValue = (tooltipValue: number) =>
    isPercentage ? (
      <GainPercent value={tooltipValue} animated={false} full />
    ) : (
      <GainAmount value={tooltipValue} currency={currency} displayCurrency={false} />
    );

  const valueTooltipRows =
    value === undefined
      ? []
      : [
          annualizedValue !== undefined && annualizedValue !== null
            ? { label: t("common:component.annualized"), value: annualizedValue }
            : null,
          secondaryValue !== undefined && secondaryValue !== null
            ? { label: secondaryValueLabel ?? t("common:component.related"), value: secondaryValue }
            : null,
        ].filter((row): row is { label: string; value: number } => row !== null);

  const content = (
    <>
      {labelContent}

      {valueTooltipRows.length > 0 ? (
        <TooltipProvider delay={100}>
          <Tooltip>
            <TooltipTrigger render={<div className="cursor-help" />}>{displayValue}</TooltipTrigger>
            <TooltipContent className="flex flex-col gap-1">
              {valueTooltipRows.map((row) => (
                <p key={row.label} className="text-xs">
                  {row.label}: {formatTooltipValue(row.value)}
                </p>
              ))}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      ) : (
        <div>{displayValue}</div>
      )}

      {value === undefined && emptyReason && (
        <Link
          to="/health"
          title={emptyReason}
          aria-label={t("common:component.open_health_center_for", { label })}
          className="text-muted-foreground hover:text-foreground focus-visible:ring-ring text-2xs relative z-20 line-clamp-2 max-w-[11rem] rounded-sm text-center leading-tight underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:outline-none"
        >
          {emptyReason}
        </Link>
      )}
    </>
  );

  // On mobile the whole tile opens the explanation, and on every screen the
  // details panel when there is one. The trigger is a sibling
  // overlay rather than a wrapper, so the info button and Health link inside
  // the tile are not nested in another control. It sits above the animated
  // value, which isolates its own stacking context, and below the Health link.
  return (
    <div
      className={cn(
        "relative flex min-h-16 flex-col items-center justify-center space-y-1 p-4 md:p-4",
        className,
        onOpenDetails && "group hover:bg-muted/60",
      )}
    >
      {onOpenDetails ? (
        <button
          type="button"
          aria-label={label}
          aria-haspopup="dialog"
          onClick={onOpenDetails}
          className="focus-visible:outline-ring absolute inset-0 z-10 cursor-pointer rounded-[inherit] focus-visible:outline-2"
        />
      ) : (
        <Popover open={mobilePopoverOpen} onOpenChange={setMobilePopoverOpen}>
          <PopoverTrigger
            render={
              <button
                type="button"
                aria-label={t("common:component.more_info_about", { label })}
                className="focus-visible:outline-ring absolute inset-0 z-10 cursor-pointer rounded-[inherit] focus-visible:outline-2 md:hidden"
              />
            }
          />
          <PopoverContent className="w-60 text-xs md:hidden" side="top" align="center">
            {explanation}
          </PopoverContent>
        </Popover>
      )}
      {content}
    </div>
  );
};

/** Render a warning string, bolding any occurrences of the provided terms. */
function renderWarningText(text: string, boldTerms: string[]): React.ReactNode {
  const terms = boldTerms.filter(Boolean).sort((a, b) => b.length - a.length);
  if (terms.length === 0) return text;
  const escaped = terms.map((term) => term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const parts = text.split(new RegExp(`(${escaped.join("|")})`, "g"));
  return parts.map((part, index) =>
    terms.includes(part) ? (
      <strong key={index} className="text-foreground font-semibold">
        {part}
      </strong>
    ) : (
      part
    ),
  );
}

/** Normalize the `string | string[] | undefined` warning prop into a deduped, trimmed list. */
export function metricWarningItems(warningText?: string | string[]): string[] {
  return Array.from(
    new Set(
      (Array.isArray(warningText) ? warningText : warningText ? [warningText] : [])
        .map((warning) => warning.trim())
        .filter(Boolean),
    ),
  );
}

/** Shared body of a metric's info popover: explanatory text plus any calculation notes. */
export const MetricInfoPopoverBody: React.FC<{
  infoText: string;
  warningItems: string[];
  boldTerms?: string[];
}> = ({ infoText, warningItems, boldTerms = [] }) => {
  const { t } = useTranslation();

  return (
    <div className="space-y-3 p-5">
      <p className="text-muted-foreground leading-relaxed">{infoText}</p>
      {warningItems.length > 0 && (
        <div className="space-y-2 border-t pt-3">
          <div className="text-warning flex items-center gap-1.5 font-medium">
            <Icons.AlertTriangle className="h-4 w-4 shrink-0" />
            <span>
              {warningItems.length === 1
                ? t("common:component.calculation_note")
                : t("common:component.calculation_notes", { count: warningItems.length })}
            </span>
          </div>
          <ul className="text-muted-foreground max-h-[60vh] space-y-2 overflow-y-auto pe-1 leading-relaxed">
            {warningItems.map((warning, index) => (
              <li key={`${warning}-${index}`} className="flex gap-1.5">
                <span className="bg-warning/70 mt-1.5 h-1 w-1 shrink-0 rounded-full" />
                <span className="min-w-0 break-words">{renderWarningText(warning, boldTerms)}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
};
