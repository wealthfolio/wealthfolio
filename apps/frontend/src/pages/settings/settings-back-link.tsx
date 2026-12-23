import { Link } from "react-router-dom";

import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { Icons } from "@wealthfolio/ui";

/** The link from a page below a settings section back to it. */
export function SettingsBackLink({ to, label }: { to: string; label: string }) {
  // On a phone screen stacked over the section, step back to it rather than
  // opening it again on top.
  const goBack = useBackNavigation(to);

  return (
    <Link
      to={to}
      onClick={(event) => {
        event.preventDefault();
        goBack();
      }}
      className="text-muted-foreground hover:text-foreground hidden items-center gap-1.5 text-sm font-medium underline-offset-4 hover:underline sm:inline-flex"
    >
      <Icons.ArrowLeft className="h-4 w-4 rtl:rotate-180" />
      {label}
    </Link>
  );
}
