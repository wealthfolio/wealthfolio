import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import type { ExchangeRate, Holding } from "@/lib/types";
import { displayRates } from "./display-rates";

export function useHoldingCurrency(
  base: string | undefined,
  holdings: Holding[],
  exchangeRates: ExchangeRate[],
) {
  const { t } = useTranslation();
  const [selected, setSelected] = useState("");
  const rates = useMemo(() => displayRates(base, exchangeRates), [base, exchangeRates]);
  const display = rates.find((rate) => rate.currency === selected);
  const canConvert =
    rates.length > 1 ||
    (rates.length === 1 &&
      holdings.some((holding) => holding.localCurrency?.toUpperCase() !== rates[0].currency));
  const selector = canConvert && (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="outline"
            size="sm"
            className="h-10 shrink-0 rounded-full md:h-8 md:rounded-lg"
            aria-label={t("holdings:show_values_in", {
              currency: display?.currency ?? t("holdings:asset_currency"),
            })}
          />
        }
      >
        <Icons.Globe className="size-4" />
        {display?.currency}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuRadioGroup value={display?.currency ?? ""} onValueChange={setSelected}>
          <DropdownMenuRadioItem value="">{t("holdings:asset_currency")}</DropdownMenuRadioItem>
          {rates.map(({ currency }) => (
            <DropdownMenuRadioItem key={currency} value={currency}>
              {currency}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
  return { display, selector };
}

export type HoldingCurrency = ReturnType<typeof useHoldingCurrency>;
