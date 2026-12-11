import { Fragment, useState } from "react";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@wealthfolio/ui/components/ui/command";
import { FormRowLabel, FormRowValue, formRowClassName } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import {
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@wealthfolio/ui/components/ui/sheet";
import { cn } from "@wealthfolio/ui/lib/utils";
import { useTranslation } from "react-i18next";
import { useIsMobileViewport } from "@/hooks/use-platform";
import type { ImportTemplateData } from "@/lib/types";

interface TemplatePickerProps {
  templates: ImportTemplateData[];
  selectedTemplateId: string | null;
  onSelect: (templateId: string) => void;
  /** Show an inline clear (X) button when a template is selected. */
  onClear?: () => void;
  placeholder?: string;
  /**
   * On a phone, "row" draws the trigger as a form row labelled Format, for a
   * FormRowGroup; "field" (the default) as a full-width field.
   */
  phoneVariant?: "field" | "row";
}

export function TemplatePicker({
  templates,
  selectedTemplateId,
  onSelect,
  onClear,
  placeholder,
  phoneVariant = "field",
}: TemplatePickerProps) {
  const { t } = useTranslation();
  const isPhone = useIsMobileViewport();
  const resolvedPlaceholder = placeholder ?? t("activity:import.template.selectFormat");
  const [open, setOpen] = useState(false);
  const systemTemplates = templates.filter((t) => t.scope === "SYSTEM");
  const userTemplates = templates.filter((t) => t.scope === "USER");
  const selected = templates.find((t) => t.id === selectedTemplateId);

  const scopeIcon = (template: ImportTemplateData, className: string) =>
    template.scope === "SYSTEM" ? (
      <Icons.Building className={cn("text-muted-foreground shrink-0", className)} />
    ) : (
      <Icons.User className={cn("text-muted-foreground shrink-0", className)} />
    );

  const renderList = (iconClassName: string) => (
    <>
      <CommandEmpty>
        <div className="text-muted-foreground py-2 text-center text-sm">
          {t("activity:import.template.noMatching")}
        </div>
      </CommandEmpty>
      {[
        { heading: t("activity:import.template.custom"), list: userTemplates },
        { heading: t("activity:import.template.builtIn"), list: systemTemplates },
      ]
        .filter((group) => group.list.length > 0)
        .map((group, index) => (
          <Fragment key={group.heading}>
            {index > 0 && <CommandSeparator />}
            <CommandGroup heading={group.heading}>
              {group.list.map((template) => (
                <CommandItem
                  key={template.id}
                  value={template.name}
                  onSelect={() => {
                    onSelect(template.id);
                    setOpen(false);
                  }}
                  className="flex items-center gap-2"
                >
                  {scopeIcon(template, iconClassName)}
                  <span className="flex-1">
                    <bdi>{template.name}</bdi>
                  </span>
                  <Icons.Check
                    data-slot="command-item-check"
                    className={cn(
                      "h-4 w-4 shrink-0",
                      selectedTemplateId === template.id ? "opacity-100" : "opacity-0",
                    )}
                  />
                </CommandItem>
              ))}
            </CommandGroup>
          </Fragment>
        ))}
    </>
  );

  if (isPhone) {
    const label = t("activity:import.template.label");
    const trigger =
      phoneVariant === "row" ? (
        <button type="button" className={cn(formRowClassName, "min-w-0 flex-1")}>
          <FormRowLabel>{t("activity:import.phone.upload.format")}</FormRowLabel>
          <FormRowValue>{selected?.name ?? resolvedPlaceholder}</FormRowValue>
          <Icons.ChevronRight
            className="h-4 w-4 shrink-0 opacity-50 rtl:rotate-180"
            aria-hidden="true"
          />
        </button>
      ) : (
        <Button
          variant="field"
          aria-label={label}
          className="min-w-0 flex-1 justify-between rounded-lg font-normal"
        >
          {selected ? (
            <span className="flex min-w-0 items-center gap-2">
              {scopeIcon(selected, "h-4 w-4")}
              <span dir="auto" className="truncate rtl:text-right">
                {selected.name}
              </span>
            </span>
          ) : (
            <span className="text-muted-foreground truncate">{resolvedPlaceholder}</span>
          )}
          <Icons.ChevronDown className="text-muted-foreground h-4 w-4 shrink-0" />
        </Button>
      );

    return (
      <div className="flex min-w-0 items-center gap-1">
        <Sheet open={open} onOpenChange={setOpen}>
          <SheetTrigger render={trigger} />
          <SheetContent side="bottom" className="mx-1 flex h-[80vh] flex-col rounded-t-4xl p-0">
            <SheetHeader className="border-border border-b px-6 py-4">
              <SheetTitle>{t("activity:import.upload.selectFormat")}</SheetTitle>
            </SheetHeader>
            <Command className="min-h-0 flex-1 rounded-none bg-transparent px-2 [&_[data-slot=command-item]]:min-h-12 [&_[data-slot=command-item]]:gap-3 [&_[data-slot=command-item]]:text-base">
              <CommandInput placeholder={t("activity:import.template.searchFormats")} />
              <CommandList className="max-h-none min-h-0 flex-1 pb-4">
                {renderList("h-4 w-4")}
              </CommandList>
            </Command>
          </SheetContent>
        </Sheet>
        {selectedTemplateId && onClear && (
          <Button
            type="button"
            variant="ghost"
            size="icon"
            onClick={onClear}
            className="text-muted-foreground size-11 shrink-0 rounded-full"
            aria-label={t("activity:import.template.clearFormat")}
          >
            <Icons.X className="h-4 w-4" />
          </Button>
        )}
      </div>
    );
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            variant="field"
            role="combobox"
            aria-expanded={open}
            aria-label={t("activity:import.template.label")}
            className="w-full justify-between rounded-lg font-normal"
          />
        }
      >
        {selected ? (
          <span className="flex items-center gap-2 truncate">
            {scopeIcon(selected, "h-3.5 w-3.5")}
            {selected.name}
          </span>
        ) : (
          <span className="text-muted-foreground">{resolvedPlaceholder}</span>
        )}
        <div className="flex shrink-0 items-center gap-1">
          {selectedTemplateId && onClear && (
            <span
              role="button"
              tabIndex={0}
              onClick={(e) => {
                e.stopPropagation();
                onClear();
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.stopPropagation();
                  onClear();
                }
              }}
              className="text-muted-foreground hover:text-foreground rounded-sm p-0.5 transition-colors"
              aria-label={t("activity:import.template.clearFormat")}
            >
              <Icons.X className="h-3.5 w-3.5" />
            </span>
          )}
          <Icons.ChevronDown className="text-muted-foreground h-4 w-4" />
        </div>
      </PopoverTrigger>
      <PopoverContent className="w-[var(--anchor-width)] p-0" align="start">
        <Command>
          <CommandInput placeholder={t("activity:import.template.searchFormats")} className="h-9" />
          {renderList("h-3.5 w-3.5")}
        </Command>
      </PopoverContent>
    </Popover>
  );
}
