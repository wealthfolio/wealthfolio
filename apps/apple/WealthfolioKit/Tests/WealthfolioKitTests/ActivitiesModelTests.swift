import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// The list shows the answer to the search it holds now, whatever order the
/// answers come back in.
@MainActor
@Suite struct ActivitiesModelTests {
    private struct Failure: Error {}

    private nonisolated func page(_ ids: [String], of total: Int64) -> ActivityPage {
        ActivityPage(activities: ids.map(Fixtures.activity), totalCount: total)
    }

    @Test func aSlowSearchNeverReplacesANewerOne() async {
        let core = FakeCore()
        let gate = Gate()
        let slowStarted = Gate()
        core.onSearchActivities = { [page] query in
            if query.keyword == "old" {
                slowStarted.open()
                await gate.wait()
                return page(["old"], 1)
            }
            return page(["new-1", "new-2"], 2)
        }
        let model = ActivitiesModel()
        model.keyword = "old"
        let slow = Task { await model.reload(core: core) }
        await slowStarted.wait()
        model.keyword = "new"
        await model.reload(core: core)
        gate.open()
        await slow.value
        #expect(model.activities.map(\.id) == ["new-1", "new-2"])
        #expect(model.totalCount == 2)
        #expect(!model.isLoading)
    }

    @Test func aPageOfTheOldSearchIsNotAddedToTheNewOne() async {
        let core = FakeCore()
        let gate = Gate()
        let pageTwoStarted = Gate()
        core.onSearchActivities = { [page] query in
            if query.keyword == "old", query.page == 1 {
                pageTwoStarted.open()
                await gate.wait()
                return page(["old-2"], 2)
            }
            return query.keyword == "old" ? page(["old-1"], 2) : page(["new-1"], 1)
        }
        let model = ActivitiesModel()
        model.keyword = "old"
        await model.reload(core: core)
        let more = Task { await model.loadMore(core: core) }
        await pageTwoStarted.wait()
        model.keyword = "new"
        await model.reload(core: core)
        gate.open()
        await more.value
        #expect(model.activities.map(\.id) == ["new-1"])
        #expect(!model.isLoading)
        #expect(!model.hasMore)
    }

    @Test func aFailedFirstLoadIsAnErrorNotAnEmptyList() async {
        let core = FakeCore()
        core.onSearchActivities = { _ in throw Failure() }
        let model = ActivitiesModel()
        await model.reload(core: core)
        #expect(model.errorMessage != nil)
        #expect(!model.hasLoaded)
        core.onSearchActivities = { [page] _ in page([], 0) }
        await model.reload(core: core)
        #expect(model.errorMessage == nil)
        #expect(model.hasLoaded)
    }

    @Test func aFailedReloadKeepsTheRowsItHad() async {
        let core = FakeCore()
        core.onSearchActivities = { [page] _ in page(["a"], 1) }
        let model = ActivitiesModel()
        await model.reload(core: core)
        core.onSearchActivities = { _ in throw Failure() }
        await model.reload(core: core)
        #expect(model.activities.map(\.id) == ["a"])
        #expect(model.errorMessage != nil)
    }
}
