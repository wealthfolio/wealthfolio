import Foundation
import Observation
import WealthfolioBridge

public struct NetWorthSnapshot: Sendable {
    public let summary: NetWorthSummary
    public let history: NetWorthHistory
}

/// The web's Net Worth dashboard tab (`pages/net-worth/net-worth-content.tsx`):
/// today's net worth and breakdown, and its history for the selected period.
@MainActor
@Observable
public final class NetWorthModel {
    public var period: ChartPeriod = .all
    public private(set) var state: LoadState<NetWorthSnapshot> = .idle

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        let range = core.periodRange(period: period)
        do {
            async let summary = core.getNetWorth()
            async let history = core.getNetWorthHistory(range: range)
            state = .loaded(NetWorthSnapshot(summary: try await summary, history: try await history))
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}
