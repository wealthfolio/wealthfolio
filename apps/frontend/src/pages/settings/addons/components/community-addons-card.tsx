import { ExternalLink } from "@/components/external-link";
import { cn } from "@/lib/utils";
import { buttonVariants, Card, Icons } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";

const COMMUNITY_ADDONS_URL = "https://wealthfolio.app/addons/community/";

export function CommunityAddonsCard() {
  const { t } = useTranslation();

  return (
    <Card className="flex flex-col gap-4 p-6 sm:flex-row sm:items-center sm:gap-6">
      <div className="bg-muted flex size-12 shrink-0 items-center justify-center rounded-full">
        <Icons.Users className="text-muted-foreground size-6" aria-hidden="true" />
      </div>
      <div className="flex-1 space-y-1">
        <h3 className="text-lg font-semibold">{t("settings:addon_store_community_title")}</h3>
        <p className="text-muted-foreground text-sm">
          {t("settings:addon_store_community_description")}
        </p>
      </div>
      <ExternalLink
        href={COMMUNITY_ADDONS_URL}
        className={cn(buttonVariants({ variant: "outline" }), "w-full sm:w-auto")}
      >
        {t("settings:addons_browse_button")}
        <Icons.ExternalLink className="ms-2 size-4" aria-hidden="true" />
      </ExternalLink>
    </Card>
  );
}
