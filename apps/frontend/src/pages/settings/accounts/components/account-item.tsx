import { Avatar, AvatarFallback, AvatarImage } from "@wealthfolio/ui/components/ui/avatar";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@wealthfolio/ui";
import { maskAccountNumber } from "@/lib/account-number";
import type { Account, Platform } from "@/lib/types";
import { Link } from "react-router-dom";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { SettingsListMedia, SettingsListRow } from "@/components/settings-list";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { useAccountImage, useEntityImage } from "@/lib/entity-image-registry";
import { cn } from "@/lib/utils";
import { AccountOperations } from "./account-operations";

export interface AccountItemProps {
  account: Account;
  platform?: Platform | null;
  onEdit: (account: Account) => void;
  onDelete: (account: Account) => void;
  onArchive: (account: Account, archive: boolean) => void;
  onHide: (account: Account, hide: boolean) => void;
}

export function AccountItem({
  account,
  platform,
  onEdit,
  onDelete,
  onArchive,
  onHide,
}: AccountItemProps) {
  const { t } = useTranslation();
  // Check if account is synced from broker (has provider_account_id set)
  const isSynced = !!account.providerAccountId;
  const IconComponent = getAccountTypeIcon(account.accountType);
  const maskedNumber = maskAccountNumber(account.accountNumber);
  const [imageOwner, setImageOwner] = useState<"account" | "platform" | null>(null);
  const uploaded = useAccountImage(account.id, platform?.id);
  const platformImage = useEntityImage({
    entityType: "platform",
    entityId: platform?.id,
    role: "logo",
  }).dataUri;
  // The Connect logo shows only here, where it showed before uploads existed.
  const remoteLogo = isSynced ? (platform?.logoUrl ?? undefined) : undefined;
  const platformName = platform?.name || t("settings:accounts.platform_alt");

  const renderLogo = (src: string | undefined, className: string, alt: string) =>
    src ? (
      // The avatar falls back to the type icon when the logo fails to load.
      <Avatar className={cn("shrink-0 rounded-lg", className)}>
        <AvatarImage src={src} alt={alt} className="bg-white object-contain p-1" />
        <AvatarFallback className="bg-muted text-muted-foreground rounded-lg">
          <IconComponent className="size-5" />
        </AvatarFallback>
      </Avatar>
    ) : (
      <SettingsListMedia className={className}>
        <IconComponent />
      </SettingsListMedia>
    );

  return (
    <>
      <SettingsListRow
        inactive={!account.isActive}
        media={renderLogo(uploaded ?? remoteLogo, "size-9", platformName)}
        title={
          <span className="inline-flex items-center gap-1.5">
            <Link to={`/accounts/${account.id}`} className="hover:underline">
              {account.name}
            </Link>
            {isSynced && <Icons.CloudSync2 className="text-muted-foreground h-3.5 w-3.5" />}
          </span>
        }
        badges={
          <>
            {account.isArchived && (
              <Badge variant="destructive-subtle">
                <Icons.FileArchive className="me-1 h-3 w-3" />
                {t("settings:accounts.badge_archived")}
              </Badge>
            )}
            {!account.isActive && !account.isArchived && (
              <Badge variant="warning-subtle">
                <Icons.EyeOff className="me-1 h-3 w-3" />
                {t("settings:accounts.badge_hidden")}
              </Badge>
            )}
          </>
        }
        meta={
          <span className="flex flex-wrap items-center gap-x-1.5">
            <span>{account.currency}</span>
            {account.group && (
              <>
                <span>·</span>
                <span>{account.group}</span>
              </>
            )}
            {maskedNumber && (
              <>
                <span>·</span>
                <span dir="ltr" data-testid="account-item-number">
                  {maskedNumber}
                </span>
              </>
            )}
            <span>·</span>
            <TooltipProvider>
              <Tooltip>
                <TooltipTrigger
                  delay={300}
                  render={
                    account.trackingMode === "HOLDINGS" ? (
                      <span className="text-success flex cursor-help items-center gap-1">
                        <Icons.Holdings className="h-3 w-3" />
                        {t("settings:accounts.tracking_holdings")}
                      </span>
                    ) : account.trackingMode === "NOT_SET" ? (
                      <span className="text-warning flex cursor-help items-center gap-1">
                        <Icons.AlertTriangle className="h-3 w-3" />
                        {t("settings:accounts.tracking_needs_setup")}
                      </span>
                    ) : (
                      <span className="flex cursor-help items-center gap-1">
                        <Icons.Receipt className="h-3 w-3" />
                        {t("settings:accounts.tracking_transactions")}
                      </span>
                    )
                  }
                />
                <TooltipContent side="bottom">
                  <p className="text-xs">
                    {account.trackingMode === "HOLDINGS"
                      ? t("settings:accounts.tracking_tooltip_holdings")
                      : account.trackingMode === "NOT_SET"
                        ? t("settings:accounts.tracking_tooltip_needs_setup")
                        : t("settings:accounts.tracking_tooltip_transactions")}
                  </p>
                </TooltipContent>
              </Tooltip>
            </TooltipProvider>
          </span>
        }
        actions={
          <AccountOperations
            account={account}
            onEdit={onEdit}
            onDelete={onDelete}
            onArchive={onArchive}
            onHide={onHide}
            onChangeImage={setImageOwner}
            hasPlatform={!!platform}
          />
        }
      />
      {imageOwner === "account" && (
        <EntityImageDialog
          open
          onOpenChange={(open) => !open && setImageOwner(null)}
          entityType="account"
          entityId={account.id}
          role="logo"
          description={account.name}
          renderCurrent={(className) =>
            renderLogo(uploaded ?? remoteLogo, cn("rounded-full", className), account.name)
          }
          renderCandidate={(src, className) =>
            renderLogo(src, cn("rounded-full", className), account.name)
          }
        />
      )}
      {imageOwner === "platform" && platform && (
        <EntityImageDialog
          open
          onOpenChange={(open) => !open && setImageOwner(null)}
          entityType="platform"
          entityId={platform.id}
          role="logo"
          description={platformName}
          renderCurrent={(className) =>
            renderLogo(platformImage ?? remoteLogo, cn("rounded-full", className), platformName)
          }
          renderCandidate={(src, className) =>
            renderLogo(src, cn("rounded-full", className), platformName)
          }
        />
      )}
    </>
  );
}

AccountItem.Skeleton = function AccountItemSkeleton() {
  return (
    <div>
      <div className="space-y-3">
        <Skeleton className="h-5 w-2/5" />
        <Skeleton className="h-4 w-4/5" />
      </div>
    </div>
  );
};
