import Foundation
import Observation
import WealthfolioBridge

@MainActor
@Observable
public final class HoldingsModel {
    public enum Filter: String, CaseIterable, Sendable {
        case all, securities, cash
    }

    public var filter: Filter = .all
    public var searchText = ""
    public private(set) var state: LoadState<HoldingsList> = .idle
    public private(set) var valuation: CurrentValuation?

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        do {
            async let holdings = core.getHoldings(scope: .all, includeClosed: false)
            async let valuation = core.getCurrentValuation(scope: .all)
            let (list, current) = try await (holdings, valuation)
            self.valuation = current
            state = .loaded(list)
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }

    /// Rows to show: filtered by kind and search text, largest value first.
    /// Ordering and filtering only; every figure comes from the core.
    public var visibleHoldings: [HoldingRecord] {
        guard let holdings = state.value?.holdings else { return [] }
        let query = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        return holdings
            .filter { holding in
                switch filter {
                case .all: true
                case .securities: holding.holdingType != .cash
                case .cash: holding.holdingType == .cash
                }
            }
            .filter { holding in
                query.isEmpty
                    || (holding.symbol?.lowercased().contains(query) ?? false)
                    || (holding.name?.lowercased().contains(query) ?? false)
            }
            .sorted { ($0.marketValue.base ?? 0) > ($1.marketValue.base ?? 0) }
    }
}

@MainActor
@Observable
public final class HoldingDetailModel {
    public let holding: HoldingRecord
    public private(set) var prices: LoadState<[PricePoint]> = .idle

    public init(holding: HoldingRecord) {
        self.holding = holding
    }

    public func load(core: any WealthfolioCoreProtocol) async {
        guard let assetId = holding.assetId, holding.holdingType != .cash else {
            prices = .loaded([])
            return
        }
        if prices.value == nil { prices = .loading }
        do {
            prices = .loaded(try await core.getPriceHistory(assetId: assetId))
        } catch is CancellationError {
            return
        } catch {
            prices = .failed(displayMessage(for: error))
        }
    }
}
