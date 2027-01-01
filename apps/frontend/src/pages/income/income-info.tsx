import { Button, Icons, Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

/** How the figure named `label` is worked out, behind an icon beside it. */
export function IncomeInfo({ label, children }: { label: string; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size="icon-xs"
            // It stays small on touch; the variant's ::after is the tap area.
            className="text-muted-foreground/60 hover:text-foreground -my-1 size-5 shrink-0 rounded-full p-0 max-lg:size-5 max-lg:after:-inset-3 pointer-coarse:size-5 pointer-coarse:after:-inset-3"
            aria-label={t("common:component.more_info_about", { label })}
          />
        }
      >
        <Icons.Info className="size-3" aria-hidden="true" />
      </PopoverTrigger>
      <PopoverContent className="w-64 text-xs font-normal whitespace-normal" side="top">
        {children}
      </PopoverContent>
    </Popover>
  );
}
