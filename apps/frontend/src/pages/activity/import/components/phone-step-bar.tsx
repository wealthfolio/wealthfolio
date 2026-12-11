import { cn } from "@/lib/utils";
import { Spinner } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import type { ReactNode } from "react";

export interface PhoneStepBarProps {
  /** A short line on what the step still needs, or what is ready. */
  caption?: ReactNode;
  primaryLabel: ReactNode;
  onPrimary: () => void;
  primaryDisabled?: boolean;
  isLoading?: boolean;
  loadingLabel?: ReactNode;
  /** An optional quieter action before the primary one. */
  secondary?: ReactNode;
  className?: string;
  "data-testid"?: string;
}

/**
 * The wizard's actions on a phone, kept above the tab bar while the step
 * scrolls under it: the sticky bar the transfer review uses.
 */
export function PhoneStepBar({
  caption,
  primaryLabel,
  onPrimary,
  primaryDisabled = false,
  isLoading = false,
  loadingLabel,
  secondary,
  className,
  "data-testid": testId = "phone-step-bar",
}: PhoneStepBarProps) {
  return (
    <div
      className={cn(
        "bg-card/95 sticky bottom-(--mobile-nav-total-offset) z-10 mt-4 rounded-(--card-radius) border p-3 backdrop-blur-md",
        className,
      )}
      data-testid={testId}
    >
      {/* Wraps when long labels can't share one line, as in German */}
      <div className="flex flex-wrap items-center justify-end gap-3">
        {caption ? (
          <span className="text-muted-foreground min-w-0 flex-1 text-xs" aria-live="polite">
            {caption}
          </span>
        ) : (
          <span className="flex-1" />
        )}
        {secondary}
        <Button onClick={onPrimary} disabled={primaryDisabled || isLoading} className="shrink-0">
          {isLoading ? (
            <>
              <Spinner className="me-2 h-4 w-4" />
              {loadingLabel ?? primaryLabel}
            </>
          ) : (
            primaryLabel
          )}
        </Button>
      </div>
    </div>
  );
}
