import { Spinner } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";

interface ActivityPaginationProps {
  isFetching: boolean;
  totalFetched: number;
  totalCount: number;
}

export function ActivityPagination({
  isFetching,
  totalFetched,
  totalCount,
}: ActivityPaginationProps) {
  const { t } = useTranslation();
  // An empty list says so itself; "0/0 activities" under it adds nothing.
  if (totalFetched === 0) return null;

  return (
    <div className="my-3 flex shrink-0 items-center justify-center">
      <div
        role="status"
        aria-live="polite"
        className="text-muted-foreground flex items-center gap-2 text-xs"
      >
        {isFetching ? <Spinner className="h-4 w-4" aria-hidden="true" /> : null}
        <span>{t("activity:pagination_count", { fetched: totalFetched, total: totalCount })}</span>
      </div>
    </div>
  );
}
