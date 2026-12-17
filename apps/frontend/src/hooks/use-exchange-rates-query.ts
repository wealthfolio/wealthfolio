import { useQuery } from "@tanstack/react-query";
import { getExchangeRates } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";

export function useExchangeRatesQuery() {
  return useQuery({ queryKey: [QueryKeys.EXCHANGE_RATES], queryFn: getExchangeRates });
}
