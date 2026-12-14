import Foundation
import Observation
import WealthfolioBridge

/// The period Investments, Net Worth and Spending share, as on the web
/// (`use-dashboard-period.ts`): the last pick on any page moves the others.
/// Until something is picked each page shows its own preset. The core turns
/// picks into dates; this keeps the pick and remembers it.
@MainActor
@Observable
public final class DashboardPeriodModel {
    public private(set) var investments: PortfolioPeriod
    public private(set) var netWorth: PortfolioPeriod
    public private(set) var spending: SpendingPeriod
    /// Today in the settings timezone.
    public private(set) var today: CalendarDay

    @ObservationIgnored private let core: any WealthfolioCoreProtocol
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private var pick: PeriodPick?
    /// What Investments and Net Worth return to when a custom period is cleared.
    @ObservationIgnored private var lastPreset: PortfolioPreset
    @ObservationIgnored private var spendingPreset: SpendingPreset

    private enum Key {
        static let pick = "dashboard-period"
        static let lastPreset = "dashboard-interval"
        static let spendingPreset = "spending-interval"
    }

    public init(core: any WealthfolioCoreProtocol, defaults: UserDefaults = .standard) {
        self.core = core
        self.defaults = defaults
        func saved(_ key: String) -> PeriodPick? {
            defaults.string(forKey: key).flatMap { periodPickFromText(text: $0) }
        }
        let pick = saved(Key.pick)
        let lastPreset: PortfolioPreset =
            if case .portfolio(let code) = saved(Key.lastPreset) { code } else { .threeMonths }
        let spendingPreset: SpendingPreset =
            if case .spending(let code) = saved(Key.spendingPreset) { code } else { .monthToDate }
        self.pick = pick
        self.lastPreset = lastPreset
        self.spendingPreset = spendingPreset
        investments = core.portfolioPeriod(pick: pick, ownPreset: lastPreset)
        netWorth = core.portfolioPeriod(pick: pick, ownPreset: .all)
        spending = core.spendingPeriod(pick: pick, ownPick: .spending(code: spendingPreset))
        today = CalendarDay(core.today()) ?? CalendarDay(date: .now)
    }

    /// Works the dates out again, after midnight or a timezone change.
    public func refresh() {
        today = CalendarDay(core.today()) ?? today
        let investments = core.portfolioPeriod(pick: pick, ownPreset: lastPreset)
        let netWorth = core.portfolioPeriod(pick: pick, ownPreset: .all)
        let spending = core.spendingPeriod(pick: pick, ownPick: .spending(code: spendingPreset))
        if self.investments != investments { self.investments = investments }
        if self.netWorth != netWorth { self.netWorth = netWorth }
        if self.spending != spending { self.spending = spending }
    }

    public func select(_ preset: PortfolioPreset) {
        lastPreset = preset
        save(.portfolio(code: preset))
    }

    public func select(_ preset: SpendingPreset) {
        spendingPreset = preset
        lastPreset = portfolioPresetForSpending(preset: preset)
        save(.spending(code: preset))
    }

    /// A month, year or range picked on Investments or Net Worth, or an arrow.
    public func select(_ pick: PeriodPick, on period: PortfolioPeriod) {
        if let preset = period.livePreset { lastPreset = preset }
        save(pick)
    }

    public func select(onSpending pick: PeriodPick) {
        if case .spending(let preset) = pick { spendingPreset = preset }
        save(pick)
    }

    /// Back from a custom period to the preset before it.
    public func clear(onSpending: Bool = false) {
        if case .range(_, _, let window?) = pick {
            switch window.preset {
            case .portfolio(let preset): save(.portfolio(code: preset))
            case .spending(let preset): save(.spending(code: preset))
            }
        } else {
            save(onSpending ? .spending(code: spendingPreset) : .portfolio(code: lastPreset))
        }
    }

    private func save(_ pick: PeriodPick) {
        self.pick = pick
        defaults.set(periodPickToText(pick: pick), forKey: Key.pick)
        defaults.set(periodPickToText(pick: .portfolio(code: lastPreset)), forKey: Key.lastPreset)
        defaults.set(periodPickToText(pick: .spending(code: spendingPreset)), forKey: Key.spendingPreset)
        refresh()
    }
}

extension PortfolioPeriod {
    /// The dates the core's other reads take; none for the whole history.
    var dates: DateRange {
        DateRange(startDate: range?.from, endDate: range?.to)
    }

    /// Whether the period runs to today, whose value may still be partial.
    func includes(_ day: CalendarDay) -> Bool {
        range.map { $0.to >= day.isoString } ?? true
    }
}
