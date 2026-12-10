import Foundation
import WealthfolioBridge

/// Display names from the web app's locale keys.
public enum Labels {
    /// `activity:type_buy`, … for any stored activity type.
    public static func activityType(_ type: String) -> String {
        let key = "activity:type_\(type.lowercased())"
        let value = L10n.t(key)
        return value == key ? type.capitalized : value
    }

    public static func accountType(_ type: String) -> String {
        let suffix = switch type {
        case AccountKind.cryptocurrency.rawValue: "crypto"
        default: type.lowercased()
        }
        let key = "settings:accounts_form_type_\(suffix)"
        let value = L10n.t(key)
        return value == key ? type.capitalized : value
    }

    public static func trackingMode(_ mode: TrackingMode) -> String {
        switch mode {
        case .transactions: L10n.t("native:tracking_transactions")
        case .holdings: L10n.t("native:tracking_holdings")
        case .notSet: L10n.t("native:tracking_not_set")
        }
    }

    public static func returnMethod(_ method: ReturnMethod) -> String {
        switch method {
        case .timeWeighted: L10n.t("native:time_weighted")
        case .moneyWeighted: L10n.t("native:money_weighted")
        case .returnOnCost: L10n.t("native:return_on_cost")
        }
    }

    /// A net worth breakdown row, as `getNetWorthCategoryLabel` names it:
    /// built-in categories are translated, anything else keeps its own name.
    public static func netWorthCategory(_ category: String, fallback: String) -> String {
        let suffix: String? = switch category {
        case "cash": "cash"
        case "investments": "investments"
        case "properties": "properties"
        case "vehicles": "vehicles"
        case "collectibles": "collectibles"
        case "preciousMetals": "precious_metals"
        case "otherAssets": "other_assets"
        default: nil
        }
        guard let suffix else { return fallback }
        let key = "holdings:group_\(suffix)"
        let value = L10n.t(key)
        return value == key ? fallback : value
    }

    /// Period selector labels, as the web selector shows them.
    public static func period(_ period: ChartPeriod) -> String {
        switch period {
        case .oneDay: "1D"
        case .oneWeek: "1W"
        case .oneMonth: "1M"
        case .threeMonths: "3M"
        case .sixMonths: "6M"
        case .yearToDate: "YTD"
        case .oneYear: "1Y"
        case .fiveYears: "5Y"
        case .all: "ALL"
        }
    }

    public static let periods: [ChartPeriod] = [
        .oneDay, .oneWeek, .oneMonth, .threeMonths, .sixMonths, .yearToDate, .oneYear, .fiveYears, .all,
    ]
}
