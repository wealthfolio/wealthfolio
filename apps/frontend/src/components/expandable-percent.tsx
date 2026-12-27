import {
  isShortenedPercent,
  PercentText,
  Popover,
  PopoverContent,
  PopoverTrigger,
  type PercentFormatOptions,
} from "@wealthfolio/ui";
import type { ReactNode } from "react";

interface ExpandablePercentProps extends Omit<PercentFormatOptions, "full"> {
  value: number;
  /** Names the figure in the popover. */
  label?: ReactNode;
  /** Explains the figure below its digits. */
  info?: ReactNode;
  /** Replaces the visible text. */
  children?: ReactNode;
  /** The sentence around the figure: gets its place, returns the translated text. */
  around?: (figure: string) => string;
}

/** Stands for the figure while the sentence around it is translated. */
const FIGURE = "\0";

/**
 * A percentage whose shortened figure opens its full digits on a tap, for places
 * where a tap does nothing else. Any other percentage is plain text.
 */
export function ExpandablePercent({
  value,
  label,
  info,
  children,
  around,
  ...options
}: ExpandablePercentProps) {
  if (around) {
    const [before, after] = around(FIGURE).split(FIGURE);
    return (
      <>
        {before}
        <ExpandablePercent value={value} label={label} info={info} {...options}>
          {children}
        </ExpandablePercent>
        {after}
      </>
    );
  }
  const shown = children ?? <PercentText value={value} {...options} />;
  if (!isShortenedPercent(value)) return <>{shown}</>;
  return (
    <Popover>
      <PopoverTrigger className="focus-visible:ring-ring max-w-full cursor-pointer rounded-md text-start focus-visible:ring-2 focus-visible:outline-none">
        {shown}
      </PopoverTrigger>
      <PopoverContent
        className="w-auto max-w-[min(20rem,calc(100vw-2rem))] text-sm"
        side="bottom"
        align="start"
      >
        {label && <p className="mb-1 font-medium">{label}</p>}
        <p className="wrap-anywhere tabular-nums">
          <PercentText value={value} {...options} full />
        </p>
        {info && <p className="text-muted-foreground mt-2">{info}</p>}
      </PopoverContent>
    </Popover>
  );
}
