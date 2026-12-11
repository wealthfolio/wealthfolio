import { cn } from "@/lib/utils";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { ImportStep } from "../context";
import type { WizardStep } from "./wizard-step-indicator";

interface PhoneStepProgressProps {
  steps: WizardStep[];
  currentStep: ImportStep;
  /** Shown at the line's end, such as the file's row count. */
  trailing?: ReactNode;
}

/**
 * The wizard's progress on a phone: one thin bar per step and the step's name,
 * in place of the numbered circles, which take a fifth of a phone's height.
 */
export function PhoneStepProgress({ steps, currentStep, trailing }: PhoneStepProgressProps) {
  const { t } = useTranslation();
  const currentIndex = steps.findIndex((step) => step.id === currentStep);
  const current = steps[currentIndex];

  return (
    <div className="px-1 pb-3" data-testid="phone-step-progress">
      <div className="flex gap-1" aria-hidden="true">
        {steps.map((step, index) => (
          <span
            key={step.id}
            className={cn(
              "h-1 flex-1 rounded-full",
              index <= currentIndex ? "bg-primary" : "bg-muted",
            )}
          />
        ))}
      </div>
      <div className="text-muted-foreground mt-1.5 flex items-center justify-between gap-3 text-xs">
        <span>
          {t("activity:import.phone.stepOf", {
            current: currentIndex + 1,
            total: steps.length,
            name: current?.label ?? "",
          })}
        </span>
        {trailing ? <span className="shrink-0 tabular-nums">{trailing}</span> : null}
      </div>
    </div>
  );
}
