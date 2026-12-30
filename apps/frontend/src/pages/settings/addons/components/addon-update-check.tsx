import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemTitle,
} from "@wealthfolio/ui/components/ui/item";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { useTranslation } from "react-i18next";

interface AddonUpdateCheckProps {
  addonId: string;
  /** `<owner>/<repo>` on GitHub */
  repository: string;
  enabled: boolean;
  /** Error of the last check: a code from `github_releases.rs`, or the store's own text */
  error?: string;
  disabled?: boolean;
  onEnabledChange: (enabled: boolean) => void;
}

/** Lets the user ask GitHub about new versions of an add-on the store doesn't update. */
export function AddonUpdateCheck({
  addonId,
  repository,
  enabled,
  error,
  disabled = false,
  onEnabledChange,
}: AddonUpdateCheckProps) {
  const { t } = useTranslation();
  const id = `addon-update-check-${addonId}`;

  const getProblem = () => {
    if (!enabled) return null;
    if (error === "ADDON_NO_RELEASE") return t("settings:addon_update_check_no_release");
    if (error === "ADDON_RELEASE_CHECK_FAILED") return t("settings:addon_update_check_failed");
    return null;
  };
  const problem = getProblem();

  return (
    <Item className="mt-3 overflow-visible! p-0">
      <ItemContent>
        <ItemTitle>
          <Label htmlFor={id}>{t("settings:addons_check_updates")}</Label>
        </ItemTitle>
        <ItemDescription id={`${id}-description`} className="line-clamp-none text-xs">
          {t("settings:addon_update_check_description", { repository })}
        </ItemDescription>
        {problem && (
          <p id={`${id}-problem`} role="status" className="text-warning text-xs">
            {problem}
          </p>
        )}
      </ItemContent>
      {/* Below 1024px every .flex clips; the focus ring and touch area need room. */}
      <ItemActions className="overflow-visible!">
        <Switch
          id={id}
          size="sm"
          checked={enabled}
          onCheckedChange={onEnabledChange}
          disabled={disabled}
          aria-describedby={problem ? `${id}-description ${id}-problem` : `${id}-description`}
        />
      </ItemActions>
    </Item>
  );
}
