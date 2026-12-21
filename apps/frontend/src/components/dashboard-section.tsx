import { Icons } from "@wealthfolio/ui/components/ui/icons";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";

/** The padding of a dashboard card that lists rows. */
export const dashboardListClassName = "px-4 py-2 md:px-5 md:py-2";

/**
 * A row in such a card. Its padding and rounded corners carry the hover, and the negative
 * margin keeps the content on the card's padding; phones cap flex boxes at 100% (globals.css),
 * which would leave the row short by that margin.
 */
export const dashboardRowClassName = "-mx-2 w-auto max-w-none! flex-nowrap border-0 px-2 py-3.5";

/** The title above a dashboard section, with an optional subtitle and end action. */
export function DashboardSectionHeader({
  title,
  subtitle,
  action,
}: {
  title: string;
  subtitle?: ReactNode;
  action?: ReactNode;
}) {
  return (
    // When the title and action don't fit on one row (a phone, a larger text size),
    // the action wraps under the title, at the end, instead of running off the card.
    <div className="flex min-h-8 flex-wrap items-center justify-between gap-x-3 gap-y-1 pb-2">
      <div className="flex items-baseline gap-2">
        <h2 className="text-base font-semibold tracking-tight">{title}</h2>
        {subtitle != null && subtitle !== "" && (
          <span className="text-muted-foreground/60 text-xs">{subtitle}</span>
        )}
      </div>
      {action != null && <div className="ms-auto flex min-h-8 items-center gap-2">{action}</div>}
    </div>
  );
}

/** A section's link to its full page. */
export function DashboardSectionLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link
      to={to}
      className="text-muted-foreground hover:text-foreground inline-flex min-h-8 items-center gap-1 text-xs font-medium transition-colors"
    >
      {children}
      <Icons.ChevronRight className="size-3.5 shrink-0 rtl:rotate-180" />
    </Link>
  );
}
