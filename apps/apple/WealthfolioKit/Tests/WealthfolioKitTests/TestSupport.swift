import Foundation
import WealthfolioBridge
@testable import WealthfolioKit

/// A core that answers from closures. Built without a Rust object behind it,
/// so a call a test has not replaced would crash: replace what the code under
/// test calls. Never hand it to the real core.
final class FakeCore: WealthfolioCore, @unchecked Sendable {
    var onSearchActivities: @Sendable (ActivityQuery) async throws -> ActivityPage = { _ in
        ActivityPage(activities: [], totalCount: 0)
    }
    var onGetHoldings: @Sendable (PortfolioScope) async throws -> HoldingsList = { _ in
        HoldingsList(holdings: [], incompleteAccountIds: [], hasUnavailableAccounts: false)
    }
    var onGetSettings: @Sendable () async throws -> AppSettings = { Fixtures.settings() }
    private let released = Counter()

    var releaseCount: Int { released.value }

    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        super.init(unsafeFromHandle: handle)
    }

    override func searchActivities(query: ActivityQuery) async throws -> ActivityPage {
        try await onSearchActivities(query)
    }

    override func getHoldings(scope: PortfolioScope, includeClosed: Bool) async throws -> HoldingsList {
        try await onGetHoldings(scope)
    }

    override func getPriceHistory(assetId: String) async throws -> [PricePoint] { [] }

    override func getSettings() async throws -> AppSettings { try await onGetSettings() }

    override func profile() throws -> ProfileInfo {
        ProfileInfo(id: "p1", name: "Personal", avatarId: "a", lockEnabled: false)
    }

    override func profileCount() throws -> UInt32 { 1 }

    override func setEventListener(listener: CoreEventListener?) {}

    override func releaseForExit() { released.increment() }
}

final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var value: Int { lock.withLock { count } }

    @discardableResult
    func increment() -> Int {
        lock.withLock {
            count += 1
            return count
        }
    }
}

/// A door a fake's answer waits behind until the test opens it.
struct Gate: Sendable {
    private let stream: AsyncStream<Void>
    private let continuation: AsyncStream<Void>.Continuation

    init() {
        (stream, continuation) = AsyncStream<Void>.makeStream()
    }

    func open() { continuation.yield() }

    func wait() async {
        for await _ in stream { break }
    }
}

enum Fixtures {
    static func settings(onboardingCompleted: Bool = false) -> AppSettings {
        AppSettings(
            baseCurrency: "USD", timezone: "America/New_York", themeId: "signature", gainColors: "green-up",
            theme: "light", font: "font-sans", language: "en", formattingRegion: "US",
            onboardingCompleted: onboardingCompleted, defaultReturnMetric: "twr"
        )
    }

    static func activity(_ id: String) -> ActivityRecord {
        ActivityRecord(
            id: id, accountId: "acc", accountName: "Brokerage", accountCurrency: "USD",
            assetId: "", assetSymbol: "", assetName: "", instrumentType: nil,
            activityType: "DEPOSIT", subtype: nil, status: .posted,
            date: "2025-01-04T01:30:00+00:00",
            quantity: nil, unitPrice: nil, amount: 100, fee: nil, tax: nil,
            currency: "USD", fxRate: nil, needsReview: false, notes: nil
        )
    }

    static func holding(id: String = "SEC-TOTAL-ACME", value: Decimal) -> HoldingRecord {
        HoldingRecord(
            id: id, accountId: "TOTAL", holdingType: .security, isClosed: false,
            assetId: "ACME", symbol: "ACME", name: "Acme", instrumentType: nil, exchangeMic: nil,
            localCurrency: "USD", baseCurrency: "USD", quantity: 10, price: value / 10, fxRate: 1,
            marketValue: MonetaryValue(local: value, base: value), costBasis: nil,
            unrealizedGain: nil, unrealizedGainPct: nil, realizedGain: nil,
            totalGain: nil, totalGainPct: nil, income: nil,
            totalReturn: nil, totalReturnPct: nil, dayChange: nil, dayChangePct: nil,
            weight: nil, asOfDate: "2025-01-04", sourceAccountIds: ["acc"],
            baseRatios: BaseGainRatios(unrealized: nil, totalGain: nil, totalReturn: nil),
            option: nil, isAlternative: false
        )
    }
}
