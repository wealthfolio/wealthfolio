import { PORTFOLIO_ACCOUNT_TYPE } from "@/lib/constants";
import type { TFunction } from "i18next";

/** The heading an account picker shows over a group of accounts of one type. */
export function accountTypeGroupLabel(type: string, t: TFunction): string {
  switch (type) {
    case PORTFOLIO_ACCOUNT_TYPE:
      return t("common:component.account_type_portfolio");
    case "SECURITIES":
      return t("common:component.account_type_securities");
    case "CASH":
      return t("common:component.account_type_cash");
    case "CREDIT_CARD":
      return t("common:component.account_type_credit_card");
    case "CRYPTOCURRENCY":
      return t("common:component.account_type_cryptocurrency");
    default:
      return t("common:component.account_type_other");
  }
}
