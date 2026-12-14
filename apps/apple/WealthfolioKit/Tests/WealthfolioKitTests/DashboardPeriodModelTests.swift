import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// On the real core, with an empty database in a folder of its own.
@MainActor
@Suite struct DashboardPeriodModelTests {
    private let core: WealthfolioCore
    private let defaults: UserDefaults

    init() async throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let config = CoreConfig(
            dataDir: directory.path, appIdentifier: "com.teymz.wealthfolio.tests",
            profileId: nil, password: nil, folderDatabase: true, marketDataEnabled: false
        )
        core = try await Task.detached { try WealthfolioCore.open(config: config) }.value
        defaults = try #require(UserDefaults(suiteName: UUID().uuidString))
    }

    @Test func eachPageStartsOnItsOwnPeriodUntilOneIsPicked() {
        let model = DashboardPeriodModel(core: core, defaults: defaults)
        #expect(model.investments.selectedPreset == .threeMonths)
        #expect(model.netWorth.selectedPreset == .all)
        #expect(model.spending.selectedPreset == .monthToDate)
        model.select(PortfolioPreset.sixMonths)
        #expect(model.investments.selectedPreset == .sixMonths)
        #expect(model.netWorth.selectedPreset == .sixMonths)
        #expect(model.spending.selectedPreset == .sixMonths)
    }

    @Test func aPickIsRememberedAndClearedBackToThePresetBefore() {
        let model = DashboardPeriodModel(core: core, defaults: defaults)
        model.select(PortfolioPreset.oneYear)
        model.select(.month(month: "2025-03"), on: model.investments)
        #expect(model.investments.range == DayRange(from: "2025-03-01", to: "2025-03-31"))
        #expect(model.investments.isHistorical)
        let reopened = DashboardPeriodModel(core: core, defaults: defaults)
        #expect(reopened.investments == model.investments)
        #expect(reopened.spending == model.spending)
        reopened.clear()
        #expect(reopened.investments.selectedPreset == .oneYear)
    }
}
