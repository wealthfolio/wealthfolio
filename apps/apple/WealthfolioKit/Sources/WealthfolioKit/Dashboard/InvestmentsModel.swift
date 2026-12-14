import Foundation
import Observation
import WealthfolioBridge

/// The Investments page (`pages/dashboard/dashboard-content.tsx`). Each part
/// loads on its own, so changing the period leaves today's value, accounts
/// and holdings alone, and one failure leaves the rest of the page.
@MainActor
@Observable
public final class InvestmentsModel {
    /// Today's value with the account rows.
    public let valuation = LoadablePart<DashboardValuation>()
    public let history = LoadablePart<ChartSeries>()
    public let performance = LoadablePart<PerformanceReport>()
    public let returns = AccountReturnsModel()
    public let holdings = LoadablePart<TopHoldings>()
    public let goals = LoadablePart<DashboardGoals>()
    public let portfolios = LoadablePart<[SavedPortfolio]>()

    /// The saved portfolio the page is limited to; `nil` for all accounts.
    public private(set) var portfolioId: String?
    /// The saved portfolio was deleted; the page went back to all accounts.
    public var lostPortfolio = false

    @ObservationIgnored private let defaults: UserDefaults
    private static let portfolioKey = "dashboard-portfolio-id"

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        portfolioId = defaults.string(forKey: Self.portfolioKey)
    }

    public var portfolio: SavedPortfolio? {
        portfolios.value?.first { $0.id == portfolioId }
    }

    public func select(portfolioId: String?) {
        self.portfolioId = portfolioId
        defaults.set(portfolioId, forKey: Self.portfolioKey)
    }

    private var scope: PortfolioScope {
        portfolioId.map { .portfolio(portfolioId: $0) } ?? .all
    }

    public func loadPortfolios(core: any WealthfolioCoreProtocol) async {
        await portfolios.load(for: 0) { try await core.listSavedPortfolios() }
        // Only a list that was read can say the portfolio is gone.
        guard !Task.isCancelled, portfolios.errorMessage == nil, let saved = portfolios.value,
              let portfolioId, !saved.contains(where: { $0.id == portfolioId })
        else { return }
        select(portfolioId: nil)
        lostPortfolio = true
    }

    public func loadValuation(core: any WealthfolioCoreProtocol) async {
        let portfolioId = portfolioId
        await valuation.load(for: portfolioId) {
            try await core.getDashboardValuation(portfolioId: portfolioId)
        }
    }

    public func loadHoldings(core: any WealthfolioCoreProtocol) async {
        let scope = scope
        await holdings.load(for: portfolioId) {
            TopHoldings(try await core.getHoldings(scope: scope, includeClosed: false))
        }
    }

    public func loadGoals(core: any WealthfolioCoreProtocol) async {
        await goals.load(for: 0) { try await core.getDashboardGoals() }
    }

    /// The chart, the gain and the return: what a new period changes.
    public func load(period: PortfolioPeriod, core: any WealthfolioCoreProtocol) async {
        let scope = scope
        let dates = period.dates
        let key = ScopedPeriod(portfolioId: portfolioId, range: period.range)
        let scale = Self.scale(for: period)
        async let history: Void = history.load(for: key) {
            try await Self.series(core: core, scope: scope, dates: dates, scale: scale)
        }
        async let performance: Void = performance.load(for: key) {
            try await core.getPerformance(scope: scope, range: dates, withSeries: false)
        }
        _ = await (history, performance)
    }

    struct ScopedPeriod: Hashable, Sendable {
        let portfolioId: String?
        let range: DayRange?
    }

    private nonisolated static func series(
        core: any WealthfolioCoreProtocol,
        scope: PortfolioScope,
        dates: DateRange,
        scale: ChartScale
    ) async throws -> ChartSeries {
        ChartSeries(try await core.getValuationHistory(scope: scope, range: dates).map(\.chartPoint), scale: scale)
    }

    /// `dashboard-content.tsx`: the shorter the period, the less of a swing
    /// fills the chart, and the less room money put in may take.
    static func scale(for period: PortfolioPeriod) -> ChartScale {
        switch period.livePreset {
        case .oneDay, .oneWeek: .history(minSpan: 0.035, contributionSpan: nil)
        case .oneMonth, .threeMonths: .history(minSpan: 0.08, contributionSpan: 1.4)
        case .sixMonths, .yearToDate, .oneYear: .history(minSpan: 0.16, contributionSpan: 2.2)
        case .fiveYears, .all: .history(minSpan: 0.2, contributionSpan: 2.8)
        case nil: .history(minSpan: 0.12, contributionSpan: 1.8)
        }
    }

    /// The gain, unless a day of the period or today's value is incomplete:
    /// a gain against a partial value would be wrong.
    public func shownGain(period: PortfolioPeriod, today: CalendarDay) -> Decimal? {
        guard history.value?.hasGaps != true else { return nil }
        if period.includes(today), let valuation = valuation.value?.valuation, valuation.valueStatus != .complete {
            return nil
        }
        return performance.value?.gain
    }
}

/// The period's return of each account and group on screen. Rows inside a
/// closed group are not worked out until it opens.
@MainActor
@Observable
public final class AccountReturnsModel {
    public struct Request: Hashable, Sendable {
        public var accountIds: Set<String>
        public var groups: Set<[String]>

        public init(accountIds: Set<String>, groups: Set<[String]>) {
            self.accountIds = accountIds
            self.groups = groups
        }
    }

    public private(set) var accounts: [String: PerformanceReport] = [:]
    public private(set) var groups: [[String]: PerformanceReport] = [:]
    public private(set) var errorMessage: String?

    @ObservationIgnored private var key: Key?
    @ObservationIgnored private var generation = 0

    private struct Key: Equatable {
        let version: Int
        let range: DayRange?
    }

    public init() {}

    public func load(
        _ request: Request,
        period: PortfolioPeriod,
        version: Int,
        core: any WealthfolioCoreProtocol
    ) async {
        generation += 1
        let current = generation
        let key = Key(version: version, range: period.range)
        let isSame = self.key == key
        let accountIds = request.accountIds.filter { !isSame || accounts[$0] == nil }.sorted()
        let groupIds = request.groups.filter { !isSame || groups[$0] == nil }.sorted { $0.joined() < $1.joined() }
        guard !accountIds.isEmpty || !groupIds.isEmpty else { return }
        let dates = period.dates
        do {
            async let accountReports = accountIds.isEmpty
                ? [] : core.getAccountPerformances(accountIds: accountIds, range: dates)
            async let groupReports = groupIds.isEmpty
                ? [] : core.getGroupPerformances(groups: groupIds, range: dates)
            let (newAccounts, newGroups) = try await (accountReports, groupReports)
            guard current == generation, !Task.isCancelled else { return }
            let accountPairs = newAccounts.map { ($0.accountId, $0.report) }
            let groupPairs = newGroups.map { ($0.accountIds, $0.report) }
            if isSame {
                accounts.merge(accountPairs) { $1 }
                groups.merge(groupPairs) { $1 }
            } else {
                accounts = Dictionary(accountPairs) { $1 }
                groups = Dictionary(groupPairs) { $1 }
            }
            errorMessage = nil
            self.key = key
        } catch {
            guard current == generation, !Task.isCancelled, !(error is CancellationError) else { return }
            if !isSame {
                accounts = [:]
                groups = [:]
            }
            errorMessage = displayMessage(for: error)
            self.key = key
        }
    }
}

/// The securities of the holdings card: cash and alternative assets are on
/// the Net Worth page.
public struct TopHoldings: Sendable {
    public enum Gain: String, CaseIterable, Sendable {
        case daily, unrealized, pnl, `return`
    }

    public enum Order: String, CaseIterable, Sendable {
        case value, gain
    }

    /// Why the list is not the whole portfolio.
    public enum Notice: Sendable {
        /// An account has no holdings to show.
        case unavailable
        /// Accounts are still being worked out.
        case updating
    }

    public let securities: [HoldingRecord]
    public let notice: Notice?

    init(_ list: HoldingsList) {
        securities = list.holdings.filter { $0.holdingType == .security && !$0.isAlternative }
        notice = list.incompleteAccountIds.isEmpty
            ? nil
            : list.hasUnavailableAccounts ? .unavailable : .updating
    }

    public func ordered(by order: Order, gain: Gain) -> [HoldingRecord] {
        switch order {
        case .value: securities.sorted { ($0.marketValue.base ?? 0) > ($1.marketValue.base ?? 0) }
        case .gain: securities.sorted { (Self.gain(gain, of: $0).amount ?? 0) > (Self.gain(gain, of: $1).amount ?? 0) }
        }
    }

    /// The chosen gain in the base currency, with the share that matches it.
    public static func gain(_ gain: Gain, of holding: HoldingRecord) -> (amount: Decimal?, percent: Decimal?) {
        switch gain {
        case .daily: (holding.dayChange?.base, holding.dayChangePct)
        case .unrealized: (holding.unrealizedGain?.base, holding.baseRatios.unrealized)
        case .pnl: (holding.totalGain?.base, holding.baseRatios.totalGain)
        case .return: (holding.totalReturn?.base, holding.baseRatios.totalReturn)
        }
    }
}

extension ValuationPoint {
    /// `nil` for a day whose value is partial: charts leave a gap there.
    public var chartPoint: ChartPoint? {
        guard valueStatus == .complete, let day = CalendarDay(date) else { return nil }
        return ChartPoint(day: day, value: totalValue, netContribution: netContribution)
    }
}
