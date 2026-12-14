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

    /// The period selector's chips for Investments and Net Worth.
    public static let portfolioPresets: [(value: PortfolioPreset, label: String)] = [
        (.oneDay, "1D"), (.oneWeek, "1W"), (.oneMonth, "1M"), (.threeMonths, "3M"), (.sixMonths, "6M"),
        (.yearToDate, "YTD"), (.oneYear, "1Y"), (.fiveYears, "5Y"), (.all, "ALL"),
    ]

    /// Spending's chips; last month is reached by stepping back.
    /// `short` is the phone's "MTD" for "This month".
    public static func spendingPresets(short: Bool) -> [(value: SpendingPreset, label: String)] {
        let month = L10n.t(short ? "spending:period.mtdShort" : "spending:period.thisMonth")
        return [(.oneWeek, "1W"), (.monthToDate, month), (.threeMonths, "3M"), (.sixMonths, "6M"), (.yearToDate, "YTD"), (.oneYear, "1Y")]
    }

    /// Why a return cannot be given, for the codes the core names; `nil` for
    /// one it does not.
    public static func returnReason(_ code: String?) -> String? {
        let suffix: String? = switch code {
        case "MIXED_TWR_NOT_APPLICABLE", "MIXED_MONEY_WEIGHTED_NOT_APPLICABLE": "mixed_twr"
        case "HOLDINGS_TWR_NOT_APPLICABLE": "holdings_full_history"
        case "HOLDINGS_MONEY_WEIGHTED_NOT_APPLICABLE": "holdings_money_weighted"
        case "RETURN_ON_COST_NOT_APPLICABLE": "roi_holdings_only"
        case "MONEY_WEIGHTED_UNKNOWN_FLOW", "TWR_UNKNOWN_FLOW": "unknown_flow"
        case "MONEY_WEIGHTED_NO_CAPITAL", "MIXED_NON_POSITIVE_DENOMINATORS": "no_capital"
        case "MONEY_WEIGHTED_NO_SOLUTION": "no_solution"
        case "BENCHMARK_REPLAY_UNAVAILABLE": "benchmark_replay"
        case "COVERAGE_UNAVAILABLE": "coverage"
        case "TWO_VALUATION_POINTS_REQUIRED", "TWR_NO_CHAIN": "not_enough_history"
        case "MIXED_COVERAGE_DIFFERS": "mixed_coverage"
        default: nil
        }
        return suffix.map { L10n.t("performance:return_view.reason.\($0)") }
    }

    private static func webKey(_ method: ReturnMethod) -> String {
        switch method {
        case .timeWeighted: "twr"
        case .moneyWeighted: "money_weighted"
        case .returnOnCost: "return_on_cost"
        }
    }

    /// The method's full name, its short one ("TWR") and what it means.
    public static func returnName(_ method: ReturnMethod) -> String {
        L10n.t("performance:return_view.\(webKey(method))")
    }

    public static func returnShortName(_ method: ReturnMethod) -> String {
        L10n.t("performance:return_view.\(webKey(method))_short")
    }

    public static func returnExplainer(_ method: ReturnMethod) -> String {
        L10n.t("performance:return_view.\(webKey(method))_explainer")
    }

    public static func spendingCategory(_ id: String, name: String) -> String {
        L10n.builtIn("taxonomies:categoryNames.spending_categories.\(id)", name: name)
    }

    public static func assetClass(_ id: String, name: String) -> String {
        L10n.builtIn("taxonomies:categoryNames.asset_classes.\(id)", name: name)
    }

    public static func budgetGroup(_ id: String, name: String) -> String {
        L10n.builtIn("spending:budgetGroupNames.\(id)", name: name)
    }

    /// How long a goal has left.
    public static func timeLeft(_ time: GoalTimeLeft) -> String {
        switch time {
        case .noDeadline: L10n.t("dashboard:goals.time_no_deadline")
        case .due: L10n.t("dashboard:goals.time_due")
        case .left(let years, let months):
            if years == 0 {
                L10n.plural("goals:card.months_left", count: Int(months))
            } else if months == 0 {
                L10n.plural("goals:card.years_left", count: Int(years))
            } else {
                L10n.t("goals:card.years_months_left", "\(years)", "\(months)")
            }
        }
    }
}

extension ValueFormatter {
    /// The words after a page's name: "past 3 months", "June 2025", "2025".
    public func periodName(_ label: PeriodLabel) -> String {
        switch label {
        case .portfolio(let preset):
            let code = Labels.portfolioPresets.first { $0.value == preset }?.label ?? ""
            return L10n.t("ui:interval.\(code)")
        case .spending(let preset):
            let suffix = switch preset {
            case .oneWeek: "1W"
            case .monthToDate: "Mtd"
            case .lastMonth: "LastMonth"
            case .threeMonths: "3M"
            case .sixMonths: "6M"
            case .yearToDate: "Ytd"
            case .oneYear: "1Y"
            }
            return L10n.t("spending:tabContent.interval\(suffix)")
        case .month(let month): return monthName(month)
        case .year(let year): return String(year)
        case .range(let range):
            guard let from = CalendarDay(range.from), let to = CalendarDay(range.to) else { return "" }
            return dates(from: from, to: to)
        }
    }

    /// The compact form headings and columns use: "3M", else as `periodName`.
    public func periodCode(_ label: PeriodLabel) -> String {
        if case .portfolio(let preset) = label {
            return Labels.portfolioPresets.first { $0.value == preset }?.label ?? ""
        }
        return periodName(label)
    }

    /// "June 2025" for `2025-06`.
    public func monthName(_ month: String, short: Bool = false) -> String {
        guard let day = CalendarDay(month + "-01") else { return month }
        return date(day, parts: .dateTime.month(short ? .abbreviated : .wide).year())
    }

    /// What a Spending bar stands for: "14" or "Dec 1", "Oct 26", "Oct", or
    /// "Oct 25" for a month of another year.
    public func barName(_ bar: SpendingBar, size: BucketSize, today: CalendarDay) -> String {
        guard let day = CalendarDay(bar.start) else { return "" }
        switch size {
        case .day:
            return bar.start.hasSuffix("-01")
                ? date(day, parts: .dateTime.month(.abbreviated).day())
                : date(day, parts: .dateTime.day())
        case .week:
            return date(day, parts: .dateTime.month(.abbreviated).day())
        case .month:
            let month = Date.FormatStyle.dateTime.month(.abbreviated)
            let isThisYear = bar.start.prefix(4) == today.isoString.prefix(4)
            return date(day, parts: isThisYear ? month : month.year(.twoDigits))
        }
    }
}
