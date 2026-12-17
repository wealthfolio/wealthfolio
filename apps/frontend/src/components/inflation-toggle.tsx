import { getUsCpi } from "@/adapters";
import { deflator } from "@/lib/inflation";
import { QueryKeys } from "@/lib/query-keys";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { useState } from "react";
import { useTranslation } from "react-i18next";

export function useInflationToggle(firstDate: string | undefined, view: "returns" | "balances") {
  const { t } = useTranslation();
  const [requested, setRequested] = useState(false);
  const enabled = requested && !!firstDate && navigator.onLine;
  const query = useQuery({
    queryKey: [QueryKeys.US_CPI],
    queryFn: () => getUsCpi(),
    enabled,
    select: deflator,
    staleTime: 24 * 60 * 60 * 1000,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const index =
    requested && firstDate && query.data?.balanceFactor(firstDate) != null ? query.data : null;
  const control = firstDate && (
    <div className="flex flex-wrap items-center gap-2">
      <div className="bg-muted inline-flex max-w-full rounded-lg p-1">
        <Button
          size="sm"
          variant={requested ? "ghost" : "secondary"}
          aria-pressed={!requested}
          onClick={() => setRequested(false)}
        >
          {t("performance:inflation.nominal")}
        </Button>
        <Button
          size="sm"
          className="h-auto whitespace-normal"
          variant={requested ? "secondary" : "ghost"}
          aria-pressed={requested}
          onClick={() => setRequested(true)}
        >
          {t("performance:inflation.real")}
        </Button>
      </div>
      {requested && (
        <span role="status" className="text-muted-foreground text-xs">
          {index
            ? t(
                view === "returns"
                  ? "performance:inflation.returns"
                  : "performance:inflation.balances",
                { month: index.latest },
              )
            : query.isFetching
              ? t("common:loading")
              : t("performance:inflation.unavailable")}
        </span>
      )}
    </div>
  );
  return { index, control };
}
