import Foundation
import Observation
import WealthfolioBridge

/// One account on the dashboard: its live value and its period performance.
public struct DashboardAccountRow: Identifiable, Sendable {
    public let account: AccountRecord
    public let value: CurrentAccountValue?
    public let performance: PerformanceReport?
    public var id: String { account.id }
}

public struct DashboardSnapshot: Sendable {
    public let valuation: CurrentValuation
    public let history: [ValuationPoint]
    public let performance: PerformanceReport
    public let accounts: [DashboardAccountRow]
}

/// The web dashboard's data (`pages/dashboard/dashboard-content.tsx`): current
/// value, history for the selected period, period performance, accounts.
@MainActor
@Observable
public final class DashboardModel {
    public var period: ChartPeriod = .threeMonths
    public private(set) var state: LoadState<DashboardSnapshot> = .idle

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        let range = core.periodRange(period: period)
        do {
            async let valuation = core.getCurrentValuation(scope: .all)
            async let history = core.getValuationHistory(scope: .all, range: range)
            async let performance = core.getPerformance(scope: .all, range: range, withSeries: false)
            async let accounts = core.listPortfolioAccounts()
            let (currentValuation, points, report, accountList) = try await (
                valuation, history, performance, accounts
            )
            let performances = try await core.getAccountPerformances(
                accountIds: accountList.map(\.id),
                range: range
            )
            let byAccount = Dictionary(
                performances.map { ($0.accountId, $0.report) },
                uniquingKeysWith: { first, _ in first }
            )
            let values = Dictionary(
                currentValuation.accounts.map { ($0.accountId, $0) },
                uniquingKeysWith: { first, _ in first }
            )
            // Largest base value first, as the web accounts summary sorts.
            let rows = accountList
                .map { DashboardAccountRow(account: $0, value: values[$0.id], performance: byAccount[$0.id]) }
                .sorted { ($0.value?.totalValueBase ?? 0) > ($1.value?.totalValueBase ?? 0) }
            state = .loaded(
                DashboardSnapshot(
                    valuation: currentValuation,
                    history: points,
                    performance: report,
                    accounts: rows
                )
            )
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}
