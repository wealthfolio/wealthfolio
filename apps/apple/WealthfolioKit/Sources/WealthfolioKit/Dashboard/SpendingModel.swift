import Foundation
import Observation
import WealthfolioBridge

/// The Spending page (`features/spending/components/spending-tab-content.tsx`).
/// The budget card has a month of its own, which the period sets and its
/// arrows move.
@MainActor
@Observable
public final class SpendingModel {
    public let overview = LoadablePart<SpendingOverview>()
    public let budget = LoadablePart<BudgetCard>()
    public let recent = LoadablePart<RecentSpending>()
    public let event = LoadablePart<SpendingEvent?>()

    /// `nil` until the setting was read, so the page is not drawn and then
    /// taken away.
    public private(set) var isEnabled: Bool?
    /// A budget month picked with the card's arrows, until the period changes.
    public private(set) var pickedMonth: String?

    public init() {}

    public func loadSetting(core: any WealthfolioCoreProtocol) async {
        do { isEnabled = try await core.isSpendingEnabled() } catch { isEnabled = isEnabled ?? false }
    }

    public func load(period: SpendingPeriod, core: any WealthfolioCoreProtocol) async {
        async let overview: Void = overview.load(for: period) {
            try await core.getSpendingOverview(period: period)
        }
        async let recent: Void = recent.load(for: period.range) {
            try await core.getRecentSpending(range: period.range)
        }
        async let event: Void = event.load(for: period.range) {
            try await core.getSpendingEvent(range: period.range)
        }
        _ = await (overview, recent, event)
    }

    public func loadBudget(month: String, core: any WealthfolioCoreProtocol) async {
        await budget.load(for: month) { try await core.getBudgetCard(month: month) }
    }

    public func budgetMonth(for period: SpendingPeriod) -> String {
        pickedMonth ?? period.budgetMonth
    }

    public func pick(month: String?) {
        pickedMonth = month
    }
}

/// A day of recent spending.
public struct SpendingDay: Equatable, Sendable {
    public let day: String
    public let activities: [SpendingActivity]
}

extension RecentSpending {
    /// The activities under their day, in the order they came.
    public var days: [SpendingDay] {
        activities.chunked(by: \.day).map { SpendingDay(day: $0[0].day, activities: $0) }
    }
}

private extension Array {
    func chunked<Key: Equatable>(by key: (Element) -> Key) -> [[Element]] {
        reduce(into: []) { groups, element in
            if let last = groups.last?.last, key(last) == key(element) {
                groups[groups.count - 1].append(element)
            } else {
                groups.append([element])
            }
        }
    }
}
