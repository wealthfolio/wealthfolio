import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// Opening a profile either completes or leaves nothing open.
@MainActor
@Suite struct AppModelTests {
    private struct Failure: Error {}

    private func defaults() throws -> UserDefaults {
        try #require(UserDefaults(suiteName: UUID().uuidString))
    }

    @Test func aFailedOpenIsClosedAgainSoRetryCanOpen() async throws {
        let core = FakeCore()
        let attempts = Counter()
        core.onGetSettings = {
            if attempts.increment() == 1 { throw Failure() }
            return Fixtures.settings()
        }
        let opens = Counter()
        let app = AppModel(defaults: try defaults()) { _, _ in
            opens.increment()
            return CoreSession(core: core)
        }

        await app.start()
        guard case .failed = app.phase else {
            Issue.record("expected a failure, got \(app.phase)")
            return
        }
        #expect(app.session == nil)
        #expect(app.settings == nil)
        #expect(app.profile == nil)
        #expect(core.releaseCount == 1)

        await app.start()
        #expect(app.phase == .onboarding)
        #expect(app.session != nil)
        #expect(app.profile?.id == "p1")
        #expect(opens.value == 2)
        #expect(core.releaseCount == 1)
    }

    @Test func twoWindowsAskingAtOnceOpenTheProfileOnce() async throws {
        let core = FakeCore()
        let opens = Counter()
        let gate = Gate()
        let opening = Gate()
        let app = AppModel(defaults: try defaults()) { _, _ in
            opens.increment()
            opening.open()
            await gate.wait()
            return CoreSession(core: core)
        }
        let first = Task { await app.start() }
        await opening.wait()
        await app.start()
        gate.open()
        await first.value
        #expect(opens.value == 1)
        #expect(app.phase == .onboarding)
    }
}
