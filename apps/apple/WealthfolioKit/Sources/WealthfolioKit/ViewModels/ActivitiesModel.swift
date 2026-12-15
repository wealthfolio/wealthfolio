import Foundation
import Observation
import WealthfolioBridge

/// Paged activity list (`search_activities`), newest first, with keyword search.
@MainActor
@Observable
public final class ActivitiesModel {
    public static let pageSize: Int64 = 50

    public var keyword = ""
    public var accountIds: [String]?
    public private(set) var activities: [ActivityRecord] = []
    public private(set) var totalCount: Int64 = 0
    public private(set) var isLoading = false
    public private(set) var errorMessage: String?
    /// The current search has answered: an empty list means there is nothing.
    public private(set) var hasLoaded = false
    private var nextPage: Int64 = 0
    /// Counts reloads. An answer is kept only if no reload started after its
    /// request: cancelling a task does not stop a call already in the core,
    /// so a slow search can answer after a newer one.
    private var generation = 0

    public init(accountIds: [String]? = nil) {
        self.accountIds = accountIds
    }

    public var hasMore: Bool { Int64(activities.count) < totalCount }

    private func query(page: Int64) -> ActivityQuery {
        let trimmed = keyword.trimmingCharacters(in: .whitespaces)
        return ActivityQuery(
            page: page,
            pageSize: Self.pageSize,
            accountIds: accountIds,
            keyword: trimmed.isEmpty ? nil : trimmed
        )
    }

    /// Reloads from the first page.
    public func reload(core: any WealthfolioCoreProtocol) async {
        generation += 1
        let current = generation
        isLoading = true
        do {
            let page = try await core.searchActivities(query: query(page: 0))
            guard current == generation else { return }
            activities = page.activities
            totalCount = page.totalCount
            nextPage = 1
            errorMessage = nil
            hasLoaded = true
        } catch {
            guard current == generation else { return }
            if !(error is CancellationError) { errorMessage = displayMessage(for: error) }
        }
        isLoading = false
    }

    /// Appends the next page; call when the last row appears.
    public func loadMore(core: any WealthfolioCoreProtocol) async {
        guard hasMore, !isLoading else { return }
        let current = generation
        isLoading = true
        do {
            let page = try await core.searchActivities(query: query(page: nextPage))
            // A reload started meanwhile: this page belongs to the old list.
            guard current == generation else { return }
            activities.append(contentsOf: page.activities)
            totalCount = page.totalCount
            nextPage += 1
        } catch {
            guard current == generation else { return }
            if !(error is CancellationError) { errorMessage = displayMessage(for: error) }
        }
        isLoading = false
    }

    public func delete(_ activity: ActivityRecord, core: any WealthfolioCoreProtocol) async -> Bool {
        do {
            try await core.deleteActivity(activityId: activity.id)
            activities.removeAll { $0.id == activity.id }
            totalCount = max(0, totalCount - 1)
            return true
        } catch {
            errorMessage = displayMessage(for: error)
            return false
        }
    }
}

/// The activity types the native form edits in this first version. Transfers,
/// splits, credits and adjustments stay on desktop for now.
public enum ActivityKind: String, CaseIterable, Identifiable, Sendable {
    case buy = "BUY"
    case sell = "SELL"
    case dividend = "DIVIDEND"
    case interest = "INTEREST"
    case deposit = "DEPOSIT"
    case withdrawal = "WITHDRAWAL"
    case fee = "FEE"
    case tax = "TAX"

    public var id: String { rawValue }

    /// Quantity and price instead of an amount.
    public var isTrade: Bool { self == .buy || self == .sell }
    /// Needs an asset (a symbol).
    public var needsAsset: Bool { isTrade || self == .dividend }
}

/// Add/edit form. The core resolves the asset, computes what it computes for
/// the web form, and validates; its message is shown on failure.
@MainActor
@Observable
public final class ActivityFormModel {
    public let existingId: String?
    /// Flagged for review; saving a trade clears the flag, since the form
    /// shows its total.
    public let needsReview: Bool
    public var accountId: String
    public var kind: ActivityKind
    public var date: Date
    public var asset: AssetSelection?
    public var assetLabel: String?
    public var quantity: Decimal?
    public var unitPrice: Decimal?
    /// The amount, or for a trade the user's own total (`hasCustomTotal`).
    public var amount: Decimal?
    public var fee: Decimal?
    public var currency: String
    public var notes: String
    /// The trade being edited keeps the total in `amount`; otherwise the core
    /// calculates it.
    public var hasCustomTotal = false
    /// What the trade's numbers add up to, from the core.
    public private(set) var calculatedTotal: Decimal?
    public private(set) var isSaving = false
    public private(set) var errorMessage: String?

    /// The form's number fields.
    public enum Field: Hashable, Sendable {
        case quantity, unitPrice, amount, fee
    }

    /// Fields on screen whose text is not a number. Each keeps its last
    /// value, so nothing is saved until the text is put right or cleared.
    public var invalidFields: Set<Field> = []

    public var symbolQuery = ""
    public private(set) var symbolMatches: [SymbolMatch] = []
    public private(set) var isSearching = false

    public init(existing: ActivityRecord?, defaultAccount: AccountRecord?, timeZone: TimeZone) {
        existingId = existing?.id
        needsReview = existing?.needsReview ?? false
        accountId = existing?.accountId ?? defaultAccount?.id ?? ""
        // New activities start as a buy. The list opens the form only for the
        // types above, so an existing activity keeps its own.
        let kind = existing.flatMap { ActivityKind(rawValue: $0.activityType) } ?? .buy
        self.kind = kind
        // The picker shows the settings timezone; noon keeps the day stable.
        date = existing.flatMap { CalendarDay(instant: $0.date, in: timeZone)?.noon(in: timeZone) } ?? Date()
        if let existing, kind.needsAsset, !existing.assetId.isEmpty {
            asset = AssetSelection(assetId: existing.assetId, symbol: existing.assetSymbol)
            assetLabel = existing.assetSymbol
        } else {
            asset = nil
            assetLabel = nil
        }
        quantity = existing?.quantity
        unitPrice = existing?.unitPrice
        amount = existing?.amount
        fee = existing?.fee
        currency = existing?.currency ?? defaultAccount?.currency ?? "USD"
        notes = existing?.notes ?? ""
    }

    public var isEditing: Bool { existingId != nil }

    public var canSave: Bool {
        guard !isSaving, !accountId.isEmpty, !currency.isEmpty, invalidFields.isEmpty else { return false }
        if kind.needsAsset, asset == nil { return false }
        if kind.isTrade { return quantity != nil && unitPrice != nil }
        return amount != nil
    }

    public func choose(_ match: SymbolMatch) {
        asset = AssetSelection(
            assetId: match.existingAssetId,
            symbol: match.symbol,
            exchangeMic: match.exchangeMic,
            name: match.name,
            quoteCurrency: match.currency,
            quoteMode: match.quoteMode,
            providerId: match.providerId,
            providerSymbol: match.providerSymbol
        )
        assetLabel = match.symbol
        if let quoteCurrency = match.currency, !quoteCurrency.isEmpty {
            currency = quoteCurrency
        }
        symbolMatches = []
        symbolQuery = ""
    }

    /// Debounced by the caller (`.task(id: symbolQuery)` with a short sleep).
    public func searchSymbols(core: any WealthfolioCoreProtocol) async {
        let query = symbolQuery.trimmingCharacters(in: .whitespaces)
        guard query.count > 1 else {
            symbolMatches = []
            return
        }
        isSearching = true
        defer { isSearching = false }
        do {
            symbolMatches = try await core.searchSymbols(query: query)
        } catch is CancellationError {
            return
        } catch {
            symbolMatches = []
        }
    }

    /// An edited trade shows its total; a new one's is calculated on saving.
    public var showsTotal: Bool { isEditing && kind.isTrade }

    /// Reads the stored trade's total before the form opens, so a custom one
    /// is kept.
    public func loadTotal(core: any WealthfolioCoreProtocol, timeZone: TimeZone) async {
        guard let existingId, kind.isTrade else { return }
        do {
            let total = try await core.tradeTotal(activityId: existingId, input: input(timeZone: timeZone))
            hasCustomTotal = total.storedIsCustom
            calculatedTotal = total.calculated
        } catch {
            // Unknown: keep the stored total rather than replace it.
            hasCustomTotal = amount != nil
        }
    }

    /// The numbers a trade's total is calculated from.
    public struct TotalInputs: Hashable, Sendable {
        let kind: ActivityKind
        let asset: AssetSelection?
        let quantity: Decimal?
        let unitPrice: Decimal?
        let fee: Decimal?
        let currency: String
    }

    public var totalInputs: TotalInputs {
        TotalInputs(
            kind: kind, asset: asset, quantity: quantity, unitPrice: unitPrice, fee: fee, currency: currency
        )
    }

    /// Follows the edited numbers; debounced by the caller.
    public func updateCalculatedTotal(core: any WealthfolioCoreProtocol, timeZone: TimeZone) async {
        guard let existingId, kind.isTrade else { return }
        let total = try? await core.tradeTotal(activityId: existingId, input: input(timeZone: timeZone))
        guard !Task.isCancelled else { return }
        calculatedTotal = total?.calculated
    }

    /// The activity date as a local calendar day. The core reads it in the
    /// settings timezone and keeps a stored activity's time of day.
    func input(timeZone: TimeZone) -> ActivityInput {
        let trimmedNotes = notes.trimmingCharacters(in: .whitespacesAndNewlines)
        return ActivityInput(
            accountId: accountId,
            activityType: kind.rawValue,
            activityDate: CalendarDay(date: date, in: timeZone).isoString,
            asset: kind.needsAsset ? asset : nil,
            quantity: kind.isTrade ? quantity : nil,
            unitPrice: kind.isTrade ? unitPrice : nil,
            amount: kind.isTrade && !hasCustomTotal ? nil : amount,
            fee: fee,
            currency: currency.uppercased(),
            notes: trimmedNotes.isEmpty ? nil : trimmedNotes
        )
    }

    public func save(core: any WealthfolioCoreProtocol, timeZone: TimeZone) async -> Bool {
        isSaving = true
        errorMessage = nil
        defer { isSaving = false }
        do {
            if let existingId {
                _ = try await core.updateActivity(activityId: existingId, input: input(timeZone: timeZone))
            } else {
                _ = try await core.createActivity(input: input(timeZone: timeZone))
            }
            return true
        } catch {
            errorMessage = displayMessage(for: error)
            return false
        }
    }
}
