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

/// One holding, as the scope it was opened from shows it.
///
/// A reload finds the holding again by its identity in that scope, so its
/// figures follow the data. The same asset means different positions in
/// "all accounts" and in one account, which is why the scope is kept.
@MainActor
@Observable
public final class HoldingDetailModel {
    public private(set) var holding: HoldingRecord
    public let scope: PortfolioScope
    /// The scope no longer holds it (sold, or its account removed): the last
    /// figures stay on screen, marked.
    public private(set) var isGone = false
    public private(set) var prices: LoadState<[PricePoint]> = .idle

    public init(holding: HoldingRecord, scope: PortfolioScope) {
        self.holding = holding
        self.scope = scope
    }

    public func load(core: any WealthfolioCoreProtocol) async {
        async let current: Void = loadHolding(core: core)
        async let history: Void = loadPrices(core: core)
        _ = await (current, history)
    }

    /// A failed read keeps what is shown.
    private func loadHolding(core: any WealthfolioCoreProtocol) async {
        guard let list = try? await core.getHoldings(scope: scope, includeClosed: false) else { return }
        guard !Task.isCancelled else { return }
        if let current = list.holdings.first(where: { $0.id == holding.id }) {
            holding = current
            isGone = false
        } else {
            isGone = true
        }
    }

    private func loadPrices(core: any WealthfolioCoreProtocol) async {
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
