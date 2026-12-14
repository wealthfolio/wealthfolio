import Foundation
import Observation
import WealthfolioBridge

/// A period of net worth with its chart.
public struct NetWorthPeriod: Sendable {
    public let history: NetWorthHistory
    public let series: ChartSeries
    /// Change of each breakdown row, by its key.
    public let changes: [String: ValueChange]

    init(_ history: NetWorthHistory) {
        self.history = history
        series = ChartSeries(history.points.map(\.chartPoint), scale: .netWorth)
        changes = Dictionary(history.rows.map { ($0.key, $0.change) }) { first, _ in first }
    }
}

/// The Net Worth page (`pages/net-worth/net-worth-content.tsx`): today's
/// balance sheet, and what the period changed in it.
@MainActor
@Observable
public final class NetWorthModel {
    public let summary = LoadablePart<NetWorthSummary>()
    public let period = LoadablePart<NetWorthPeriod>()
    public let mortgages = LoadablePart<MortgageLinks>()
    /// Read only once the flow diagram is opened.
    public let flow = LoadablePart<NetWorthFlowDiagram?>()

    public init() {}

    public func loadSummary(core: any WealthfolioCoreProtocol) async {
        async let summary: Void = summary.load(for: 0) { try await core.getNetWorth() }
        async let mortgages: Void = mortgages.load(for: 0) { try await core.getMortgageLinks() }
        _ = await (summary, mortgages)
    }

    public func load(period: PortfolioPeriod, core: any WealthfolioCoreProtocol) async {
        await self.period.load(for: period.range) {
            NetWorthPeriod(try await core.getNetWorthHistory(period: period))
        }
    }

    public func loadFlow(core: any WealthfolioCoreProtocol) async {
        await flow.load(for: 0) { try await core.getNetWorthFlow() }
    }
}

extension NetWorthPoint {
    /// `nil` for a day whose value is partial: charts leave a gap there.
    var chartPoint: ChartPoint? {
        guard valueStatus == .complete, let day = CalendarDay(date) else { return nil }
        return ChartPoint(day: day, value: netWorth, assets: totalAssets, liabilities: totalLiabilities)
    }
}

/// One category's detail: its value over the period.
@MainActor
@Observable
public final class NetWorthTrendModel {
    public let trend = LoadablePart<ChartSeries>()

    public init() {}

    public func load(key: String, period: PortfolioPeriod, core: any WealthfolioCoreProtocol) async {
        await trend.load(for: key) {
            ChartSeries(
                try await core.getNetWorthTrend(period: period, key: key).map { point in
                    CalendarDay(point.date).map { ChartPoint(day: $0, value: point.value) }
                },
                scale: .netWorth
            )
        }
    }
}

/// The investments of the breakdown by asset class, then the holdings of the
/// class that was picked.
@MainActor
@Observable
public final class InvestmentClassesModel {
    public let classes = LoadablePart<[InvestmentClass]>()
    public let holdings = LoadablePart<[ClassHolding]>()

    public init() {}

    public func loadClasses(core: any WealthfolioCoreProtocol) async {
        await classes.load(for: 0) { try await core.getInvestmentClasses() }
    }

    public func loadHoldings(categoryId: String, core: any WealthfolioCoreProtocol) async {
        await holdings.load(for: categoryId) { try await core.getClassHoldings(categoryId: categoryId) }
    }
}
