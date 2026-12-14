import Foundation
import WealthfolioBridge

/// The largest categories a small chart has room for, with the rest drawn as
/// one piece. Uncategorized spending is never part of the rest; the list gives
/// it a row of its own.
public struct SpendingFold: Equatable, Sendable {
    public let shown: [SpendingCategoryAmount]
    public let uncategorized: SpendingCategoryAmount?
    public let restCount: Int
    public let restAmount: Decimal
    public let restShare: Decimal

    public init(_ categories: [SpendingCategoryAmount], showing limit: Int) {
        let named = categories.filter { $0.kind != .uncategorized }
        let rest = named.dropFirst(limit)
        shown = Array(named.prefix(limit))
        uncategorized = categories.first { $0.kind == .uncategorized }
        restCount = rest.count
        restAmount = rest.reduce(0) { $0 + $1.amount }
        restShare = rest.reduce(0) { $0 + $1.share }
    }
}
