import Foundation
import Observation
import WealthfolioBridge

/// The account types the native form offers, as the web schema allows.
public enum AccountKind: String, CaseIterable, Identifiable, Sendable {
    case securities = "SECURITIES"
    case cash = "CASH"
    case creditCard = "CREDIT_CARD"
    case cryptocurrency = "CRYPTOCURRENCY"
    public var id: String { rawValue }
}

@MainActor
@Observable
public final class AccountsModel {
    public var showsArchived = false
    public private(set) var state: LoadState<[AccountRecord]> = .idle
    public private(set) var values: [String: CurrentAccountValue] = [:]

    public init() {}

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        do {
            let accounts = try await core.listAccounts(includeArchived: showsArchived)
            let valuation = try? await core.getCurrentValuation(
                scope: .accounts(accountIds: accounts.map(\.id))
            )
            values = Dictionary(
                (valuation?.accounts ?? []).map { ($0.accountId, $0) },
                uniquingKeysWith: { first, _ in first }
            )
            state = .loaded(accounts)
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }

    /// Accounts grouped by their `group` (ungrouped last), names sorted.
    public var groups: [AccountGroup] {
        let accounts = state.value ?? []
        let grouped = Dictionary(grouping: accounts) { $0.group?.isEmpty == false ? $0.group : nil }
        return grouped
            .map { entry in
                AccountGroup(
                    title: entry.key,
                    accounts: entry.value.sorted {
                        $0.name.localizedStandardCompare($1.name) == .orderedAscending
                    }
                )
            }
            .sorted { lhs, rhs in
                switch (lhs.title, rhs.title) {
                case (nil, _): false
                case (_, nil): true
                case let (left?, right?): left.localizedStandardCompare(right) == .orderedAscending
                }
            }
    }
}

public struct AccountGroup: Identifiable, Sendable {
    public let title: String?
    public let accounts: [AccountRecord]
    public var id: String { title ?? "" }
}

public struct AccountDetailSnapshot: Sendable {
    public let account: AccountRecord
    public let valuation: CurrentValuation
    public let history: [ValuationPoint]
    public let performance: PerformanceReport
    public let recentActivities: [ActivityRecord]
}

@MainActor
@Observable
public final class AccountDetailModel {
    public let accountId: String
    public var period: ChartPeriod = .oneYear
    public private(set) var state: LoadState<AccountDetailSnapshot> = .idle

    public init(accountId: String) {
        self.accountId = accountId
    }

    public func load(core: any WealthfolioCoreProtocol) async {
        if state.value == nil { state = .loading }
        let scope = PortfolioScope.account(accountId: accountId)
        let range = core.periodRange(period: period)
        do {
            async let account = core.getAccount(accountId: accountId)
            async let valuation = core.getCurrentValuation(scope: scope)
            async let history = core.getValuationHistory(scope: scope, range: range)
            async let performance = core.getPerformance(scope: scope, range: range, withSeries: false)
            async let activities = core.searchActivities(
                query: ActivityQuery(page: 0, pageSize: 10, accountIds: [accountId])
            )
            let snapshot = try await AccountDetailSnapshot(
                account: account,
                valuation: valuation,
                history: history,
                performance: performance,
                recentActivities: activities.activities
            )
            state = .loaded(snapshot)
        } catch is CancellationError {
            return
        } catch {
            state = .failed(displayMessage(for: error))
        }
    }
}

/// Create/edit form. Checks only what makes the form unusable (an empty
/// name or currency); the core validates the rest and its message is shown.
@MainActor
@Observable
public final class AccountFormModel {
    public let existing: AccountRecord?
    public var name: String
    public var kind: AccountKind
    public var group: String
    public var currency: String
    public var accountNumber: String
    public var trackingMode: TrackingMode
    public var isDefault: Bool
    public var isActive: Bool
    public var isArchived: Bool
    public private(set) var isSaving = false
    public private(set) var errorMessage: String?

    public init(existing: AccountRecord?, baseCurrency: String) {
        self.existing = existing
        name = existing?.name ?? ""
        kind = existing.flatMap { AccountKind(rawValue: $0.accountType) } ?? .securities
        group = existing?.group ?? ""
        currency = existing?.currency ?? baseCurrency
        accountNumber = existing?.accountNumber ?? ""
        trackingMode = existing?.trackingMode ?? .transactions
        isDefault = existing?.isDefault ?? false
        isActive = existing?.isActive ?? true
        isArchived = existing?.isArchived ?? false
    }

    public var isEditing: Bool { existing != nil }

    public var canSave: Bool {
        !isSaving
            && !name.trimmingCharacters(in: .whitespaces).isEmpty
            && !currency.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private var input: AccountInput {
        let trimmedGroup = group.trimmingCharacters(in: .whitespaces)
        let trimmedNumber = accountNumber.trimmingCharacters(in: .whitespaces)
        return AccountInput(
            name: name.trimmingCharacters(in: .whitespaces),
            accountType: kind.rawValue,
            group: trimmedGroup.isEmpty ? nil : trimmedGroup,
            currency: currency.uppercased(),
            isDefault: isDefault,
            isActive: isActive,
            isArchived: isArchived,
            trackingMode: trackingMode,
            accountNumber: trimmedNumber.isEmpty ? nil : trimmedNumber
        )
    }

    /// Returns the saved account, or nil with `errorMessage` set.
    public func save(core: any WealthfolioCoreProtocol) async -> AccountRecord? {
        isSaving = true
        errorMessage = nil
        defer { isSaving = false }
        do {
            if let existing {
                return try await core.updateAccount(accountId: existing.id, input: input)
            }
            return try await core.createAccount(input: input)
        } catch {
            errorMessage = displayMessage(for: error)
            return nil
        }
    }
}
