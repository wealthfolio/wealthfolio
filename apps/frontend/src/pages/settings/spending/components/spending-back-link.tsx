import { useTranslation } from "react-i18next";

import { SettingsBackLink } from "../../settings-back-link";

export function SpendingBackLink() {
  const { t } = useTranslation();
  return (
    <SettingsBackLink to="/settings/spending" label={t("settings:spending.back_to_tracker")} />
  );
}
