import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button, Icons } from "@wealthfolio/ui";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";

export type ImportTarget = "merge" | "new";

interface ImportTaxonomyMenuProps {
  /** Offer importing into the classification on screen, not only as a new one. */
  canMerge: boolean;
  disabled?: boolean;
  onImport: (target: ImportTarget, json: string) => void;
}

/** Picks where an exported taxonomy file goes, then reads the file. */
export function ImportTaxonomyMenu({ canMerge, disabled, onImport }: ImportTaxonomyMenuProps) {
  const { t } = useTranslation();
  const inputRef = useRef<HTMLInputElement>(null);
  const [target, setTarget] = useState<ImportTarget>("new");

  const choose = (next: ImportTarget) => {
    setTarget(next);
    inputRef.current?.click();
  };

  return (
    <>
      <input
        ref={inputRef}
        type="file"
        accept=".json,application/json"
        className="hidden"
        data-testid="taxonomy-import-file"
        onChange={async (event) => {
          const file = event.currentTarget.files?.[0];
          event.currentTarget.value = "";
          if (!file) return;
          let json: string;
          try {
            json = await file.text();
          } catch {
            toast.error(t("settings:tax_import_error"));
            return;
          }
          onImport(target, json);
        }}
      />
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button variant="outline" size="sm" disabled={disabled} />}>
          <Icons.Upload className="me-2 h-4 w-4" />
          {t("common:import")}
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-48">
          {canMerge && (
            <DropdownMenuItem onClick={() => choose("merge")}>
              {t("settings:tax_import_into")}
            </DropdownMenuItem>
          )}
          <DropdownMenuItem onClick={() => choose("new")}>
            {t("settings:tax_import_as_new")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );
}
