import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// A holding's detail follows the data, in the scope it was opened from.
@MainActor
@Suite struct HoldingDetailModelTests {
    private struct Failure: Error {}

    private nonisolated func list(_ holdings: [HoldingRecord]) -> HoldingsList {
        HoldingsList(holdings: holdings, incompleteAccountIds: [], hasUnavailableAccounts: false)
    }

    @Test func aReloadShowsTheHoldingAsItIsNow() async {
        let core = FakeCore()
        let scopes = Scopes()
        core.onGetHoldings = { [list] scope in
            scopes.add(scope)
            return list([Fixtures.holding(id: "other", value: 1), Fixtures.holding(value: 1500)])
        }
        let scope = PortfolioScope.portfolio(portfolioId: "p")
        let model = HoldingDetailModel(holding: Fixtures.holding(value: 1000), scope: scope)
        await model.load(core: core)
        #expect(model.holding.marketValue.base == 1500)
        #expect(!model.isGone)
        #expect(scopes.all == [scope])
    }

    @Test func aHoldingTheScopeNoLongerHasKeepsItsLastFigures() async {
        let core = FakeCore()
        core.onGetHoldings = { [list] _ in list([]) }
        let model = HoldingDetailModel(holding: Fixtures.holding(value: 1000), scope: .all)
        await model.load(core: core)
        #expect(model.isGone)
        #expect(model.holding.marketValue.base == 1000)
    }

    @Test func aFailedReadKeepsWhatIsShown() async {
        let core = FakeCore()
        core.onGetHoldings = { _ in throw Failure() }
        let model = HoldingDetailModel(holding: Fixtures.holding(value: 1000), scope: .all)
        await model.load(core: core)
        #expect(!model.isGone)
        #expect(model.holding.marketValue.base == 1000)
    }
}

private final class Scopes: @unchecked Sendable {
    private let lock = NSLock()
    private var seen: [PortfolioScope] = []

    var all: [PortfolioScope] { lock.withLock { seen } }

    func add(_ scope: PortfolioScope) {
        lock.withLock { seen.append(scope) }
    }
}
