import Foundation
import Observation
import WealthfolioBridge

/// Performance for the whole portfolio or one account over a period, with
/// the cumulative return series for the chart.
@MainActor
@Observable
public final class PerformanceModel {
    public var period: ChartPeriod = .oneYear
    public var accountId: String?
    public private(set) var accounts: [AccountRecord] = []
    public private(set) var state: LoadState<PerformanceReport> = .idle

    public init() {}

    public var scope: PortfolioScope {
        accountId.map { .account(accountId: $0) } ?? .all
    }

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        do {
            accounts = try await core.listPortfolioAccounts(includeHidden: false)
            if let accountId, !accounts.contains(where: { $0.id == accountId }) {
                self.accountId = nil
            }
            let range = core.periodRange(period: period)
            state = .loaded(try await core.getPerformance(scope: scope, range: range, withSeries: true))
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}

extension PerformanceReport {
    /// The series of the method the presented return comes from.
    public var presentedSeries: [ReturnPoint] {
        switch presentedReturn?.method {
        case .moneyWeighted: moneyWeighted.series
        case .returnOnCost: returnOnCost.series
        case .timeWeighted, nil: timeWeighted.series
        }
    }
}

@MainActor
@Observable
public final class MarketDataModel {
    public private(set) var state: LoadState<[MarketDataProviderStatus]> = .idle

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        do {
            let providers = try await core.getMarketDataProviders()
            state = .loaded(providers.sorted { $0.priority < $1.priority })
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}
