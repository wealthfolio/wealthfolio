import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

@Suite struct SpendingFoldTests {
    private func category(_ id: String, _ amount: Decimal, _ kind: SpendingCategoryKind = .category) -> SpendingCategoryAmount {
        SpendingCategoryAmount(
            kind: kind, categoryId: id, name: id, color: nil, icon: nil,
            amount: amount, share: amount / 100, transactionCount: 1
        )
    }

    @Test func uncategorizedSpendingIsNeverFoldedIntoTheRest() {
        let fold = SpendingFold(
            [category("a", 50), category("b", 30), category("c", 10), category("d", 6), category("", 4, .uncategorized)],
            showing: 2
        )
        #expect(fold.shown.map(\.categoryId) == ["a", "b"])
        #expect(fold.uncategorized?.amount == 4)
        #expect(fold.restCount == 2)
        #expect(fold.restAmount == 16)
        #expect(fold.restShare == Decimal(string: "0.16"))
    }

    @Test func recentActivitiesSitUnderTheirDayInOrder() {
        func activity(_ id: String, _ day: String) -> SpendingActivity {
            SpendingActivity(
                activityId: id, day: day, payee: nil, amount: 1, currency: "USD",
                isOutflow: true, category: nil, needsReview: false
            )
        }
        let recent = RecentSpending(
            activities: [activity("1", "2026-11-01"), activity("2", "2026-10-31"), activity("3", "2026-10-31")],
            uncategorizedCount: 0
        )
        #expect(recent.days.map(\.day) == ["2026-11-01", "2026-10-31"])
        #expect(recent.days.map { $0.activities.map(\.activityId) } == [["1"], ["2", "3"]])
    }
}
