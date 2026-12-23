import { useTranslation } from "react-i18next";

import {
  Button,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuTrigger,
  Icons,
} from "@wealthfolio/ui";

/** Something the transaction list can show or leave out. */
export interface TransactionsDisplayOption {
  id: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}

/** The list header's menu of what the rows show. */
export function TransactionsDisplayMenu({ options }: { options: TransactionsDisplayOption[] }) {
  const { t } = useTranslation();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="outline"
            size="icon-xs"
            className="rounded-lg"
            title={t("holdings:display_options")}
            aria-label={t("holdings:display_options")}
          />
        }
      >
        <Icons.Settings2 className="h-4 w-4" />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {options.map((option) => (
          <DropdownMenuCheckboxItem
            key={option.id}
            checked={option.checked}
            onCheckedChange={(checked) => option.onChange(checked)}
          >
            {option.label}
          </DropdownMenuCheckboxItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
