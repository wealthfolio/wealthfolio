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

/// Accounts sharing a group name, shown as one row that opens to list them
/// (`accounts-summary.tsx`). Hidden members count toward the group's value
/// and gain but get no row of their own.
public struct DashboardAccountGroup: Identifiable, Sendable {
    public let name: String
    /// The visible members, largest base value first.
    public let accounts: [DashboardAccountRow]
    /// Every member's value, hidden ones included, as one scope.
    public let value: CurrentValuation
    public let performance: PerformanceReport?
    public var id: String { name }
}

public struct DashboardSnapshot: Sendable {
    public let valuation: CurrentValuation
    public let history: [ValuationPoint]
    public let performance: PerformanceReport
    /// The visible accounts, largest base value first.
    public let accounts: [DashboardAccountRow]
    /// Groups with a visible member, largest value first.
    public let groups: [DashboardAccountGroup]
    /// Visible accounts without a group, largest base value first.
    public let ungrouped: [DashboardAccountRow]
}

/// The web dashboard's data (`pages/dashboard/dashboard-content.tsx`): current
/// value, history for the selected period, period performance, accounts.
@MainActor
@Observable
public final class DashboardModel {
    public var period: ChartPeriod = .threeMonths
    public private(set) var state: LoadState<DashboardSnapshot> = .idle

    /// The web's name for accounts without a group; they are listed alone.
    static let uncategorized = "Uncategorized"

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        let range = core.periodRange(period: period)
        do {
            async let valuation = core.getCurrentValuation(scope: .all)
            async let history = core.getValuationHistory(scope: .all, range: range)
            async let performance = core.getPerformance(scope: .all, range: range, withSeries: false)
            async let accounts = core.listPortfolioAccounts(includeHidden: true)
            let (currentValuation, points, report, accountList) = try await (
                valuation, history, performance, accounts
            )
            let visible = accountList.filter(\.isActive)
            // Hidden accounts still belong to their group's totals.
            let members = Dictionary(grouping: accountList) { $0.group ?? Self.uncategorized }
                .filter { name, accounts in name != Self.uncategorized && accounts.contains(where: \.isActive) }
            async let accountPerformances = core.getAccountPerformances(
                accountIds: visible.map(\.id),
                range: range
            )
            async let groupPerformances = core.getGroupPerformances(
                groups: members.values.map { $0.map(\.id) },
                range: range
            )
            let (performances, groupReports) = try await (accountPerformances, groupPerformances)

            let byAccount = Dictionary(
                performances.map { ($0.accountId, $0.report) },
                uniquingKeysWith: { first, _ in first }
            )
            let values = Dictionary(
                currentValuation.accounts.map { ($0.accountId, $0) },
                uniquingKeysWith: { first, _ in first }
            )
            // Largest base value first, as the web accounts summary sorts.
            let rows = visible
                .map { DashboardAccountRow(account: $0, value: values[$0.id], performance: byAccount[$0.id]) }
                .sorted { ($0.value?.totalValueBase ?? 0) > ($1.value?.totalValueBase ?? 0) }
            let byGroup = Dictionary(
                groupReports.map { (Set($0.accountIds), $0.report) },
                uniquingKeysWith: { first, _ in first }
            )
            var groups: [DashboardAccountGroup] = []
            for (name, accounts) in members {
                let ids = accounts.map(\.id)
                let groupValue = try await core.getCurrentValuation(scope: .accounts(accountIds: ids))
                groups.append(
                    DashboardAccountGroup(
                        name: name,
                        accounts: rows.filter { $0.account.group == name },
                        value: groupValue,
                        performance: byGroup[Set(ids)]
                    )
                )
            }
            groups.sort { ($0.value.totalValue, $1.name) > ($1.value.totalValue, $0.name) }
            state = .loaded(
                DashboardSnapshot(
                    valuation: currentValuation,
                    history: points,
                    performance: report,
                    accounts: rows,
                    groups: groups,
                    ungrouped: rows.filter { ($0.account.group ?? Self.uncategorized) == Self.uncategorized }
                )
            )
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}
