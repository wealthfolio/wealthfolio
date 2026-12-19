import * as React from "react";
import { cn } from "../../lib/utils";
import { isShortenedPercent, percentNumberFormat, type PercentFormatOptions } from "../../lib/formatting";
import { useLocalizationSettings, useNumberFormatting } from "../formatting-provider";

type GainPercentVariant = "text" | "badge";

interface GainPercentProps extends React.HTMLAttributes<HTMLDivElement> {
  value: number;
  animated?: boolean;
  variant?: GainPercentVariant;
  showSign?: boolean;
  invertColor?: boolean;
  /** Writes every digit of a very large percentage instead of shortening it. */
  full?: boolean;
}

/**
 * A percentage as text. A very large one is shortened on screen; hovering it and
 * screen readers give every digit. `children` replaces the visible text.
 */
export function PercentText({
  value,
  children,
  ...options
}: PercentFormatOptions & { value: number; children?: React.ReactNode }) {
  const { formatPercent } = useNumberFormatting();
  const shown = children ?? formatPercent(value, options);
  if (options.full || !isShortenedPercent(value)) return <>{shown}</>;
  const full = formatPercent(value, { ...options, full: true });
  return (
    <span className="relative" title={full}>
      <span aria-hidden="true">{shown}</span>
      <span className="sr-only">{full}</span>
    </span>
  );
}

function normalizeDisplayPercent(value: number) {
  return Math.abs(value) < 0.00005 ? 0 : value;
}

function AnimatedNumber({
  value,
  locale,
  format,
  fallback,
}: {
  value: number;
  locale: string;
  format: Intl.NumberFormatOptions;
  fallback: string;
}) {
  const [NumberFlow, setNumberFlow] = React.useState<typeof import("@number-flow/react").default | null>(null);

  React.useEffect(() => {
    import("@number-flow/react").then((module) => {
      setNumberFlow(module.default);
    });
  }, []);

  // NumberFlow can't draw scientific notation, leaves out digits that aren't 0-9 (ar-EG),
  // and lays its parts out left to right, which reverses a figure with an Arabic unit.
  const isDrawable =
    format.notation !== "scientific" &&
    format.notation !== "engineering" &&
    new Intl.NumberFormat(locale).resolvedOptions().numberingSystem === "latn" &&
    !/\p{Script=Arabic}/u.test(fallback);
  if (!NumberFlow || !isDrawable) {
    return <span>{fallback}</span>;
  }

  return (
    <NumberFlow
      value={value}
      animated={true}
      format={format as React.ComponentProps<typeof NumberFlow>["format"]}
      locales={locale}
    />
  );
}

export function GainPercent({
  value,
  animated = false,
  variant = "text",
  showSign = true,
  invertColor = false,
  full = false,
  className,
  ...props
}: GainPercentProps) {
  const { locale } = useLocalizationSettings();
  const { formatPercent } = useNumberFormatting();
  const displayValue = normalizeDisplayPercent(value);
  const options: PercentFormatOptions = { signDisplay: showSign ? "exceptZero" : "never", full };
  const gainColor = invertColor ? "text-loss" : "text-gain";
  const lossColor = invertColor ? "text-gain" : "text-loss";
  // The badge sits on the gain or loss subtle surface with its text colour; text on a
  // 10% tint of itself stays under 4.5:1.
  const gainBadge = invertColor
    ? "bg-loss-subtle text-loss-subtle-foreground"
    : "bg-gain-subtle text-gain-subtle-foreground";
  const lossBadge = invertColor
    ? "bg-gain-subtle text-gain-subtle-foreground"
    : "bg-loss-subtle text-loss-subtle-foreground";
  return (
    <div
      className={cn(
        "amount inline-flex items-center justify-end text-end text-sm",
        displayValue > 0 ? gainColor : displayValue < 0 ? lossColor : "text-foreground",
        variant === "badge" && [
          "ps-2.25 rounded-md py-px pe-3 font-light",
          displayValue > 0 ? gainBadge : displayValue < 0 ? lossBadge : "bg-foreground/10",
        ],
        className,
      )}
      {...props}
    >
      <PercentText value={displayValue} {...options}>
        {animated ? (
          <AnimatedNumber
            value={displayValue}
            locale={locale}
            format={percentNumberFormat(displayValue, options)}
            fallback={formatPercent(displayValue, options)}
          />
        ) : undefined}
      </PercentText>
    </div>
  );
}
