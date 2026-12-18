import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { type ReactElement, useState } from "react";
import { useTranslation } from "react-i18next";

interface HoldingPerformanceHintProps {
  isFallback: boolean;
  insideLink?: boolean;
  children: ReactElement;
}

export function HoldingPerformanceHint({
  isFallback,
  insideLink,
  children,
}: HoldingPerformanceHintProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (!isFallback) return children;

  return (
    <Tooltip open={open} onOpenChange={setOpen}>
      <TooltipTrigger
        render={children}
        tabIndex={insideLink ? undefined : 0}
        onClick={(event) => {
          // The figure sits inside a row link on mobile. Only a tap on
          // this figure opens the explanation instead of following the link.
          if ("pointerType" in event.nativeEvent && event.nativeEvent.pointerType === "touch") {
            event.preventDefault();
            setOpen(true);
          }
        }}
      />
      <TooltipContent role="tooltip" side="bottom">
        {t("holdings:unrealized_only_hint")}
      </TooltipContent>
    </Tooltip>
  );
}
