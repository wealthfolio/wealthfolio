import Foundation
import Observation
import WealthfolioBridge

/// What the launcher can find (`app-launcher.tsx`).
public struct LauncherItem: Identifiable, Equatable, Sendable {
    public enum Section: Int, CaseIterable, Sendable {
        case recent, add, navigation, appearance, tools, holdings, accounts
    }

    public let id: String
    public let section: Section
    public let title: String
    /// A holding's name beside its symbol.
    public let detail: String?
    /// English words that also find it, as on the web.
    public let keywords: [String]
    public let icon: String
    /// The same item under Recent has an id of its own.
    public var source: String { id.hasPrefix("recent:") ? String(id.dropFirst(7)) : id }

    public init(
        _ id: String, _ section: Section, title: String, detail: String? = nil, keywords: [String] = [], icon: String
    ) {
        self.id = id
        self.section = section
        self.title = title
        self.detail = detail
        self.keywords = keywords
        self.icon = icon
    }

    func matches(_ query: String) -> Bool {
        query.isEmpty || ([title, detail ?? ""] + keywords).contains { $0.localizedCaseInsensitiveContains(query) }
    }
}

@MainActor
@Observable
public final class LauncherModel {
    public var query = "" {
        didSet { if query != oldValue { selectFirst() } }
    }
    public private(set) var selectedId: String?
    /// Holdings by asset, for opening the one that was picked.
    public private(set) var holdings: [String: HoldingRecord] = [:]

    private var actions: [LauncherItem] = []
    private var records: [LauncherItem] = []
    private var recentIds: [String]
    private let defaults: UserDefaults
    private static let recentKey = "launcher.recent"
    /// The last two picks, above the Add actions.
    private static let recentLimit = 2

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        recentIds = defaults.stringArray(forKey: Self.recentKey) ?? []
    }

    /// The pages and actions the app offers, in their order.
    public func show(actions: [LauncherItem]) {
        self.actions = actions
        selectFirst()
    }

    /// Holdings by symbol and accounts by name, each once.
    public func load(core: any WealthfolioCoreProtocol, accountIcon: (String) -> String) async {
        async let holdings = try? core.getHoldings(scope: .all, includeClosed: false).holdings
        async let accounts = try? core.listAccounts(includeArchived: false)
        let (held, open) = await (holdings ?? [], accounts ?? [])
        guard !Task.isCancelled else { return }
        self.holdings = Dictionary(
            held.filter { $0.holdingType != .cash && $0.assetId != nil }.map { ($0.assetId!, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        var symbols = Set<String>()
        records = held
            .filter { $0.holdingType != .cash && $0.assetId != nil }
            .compactMap { holding in
                guard let id = holding.assetId, let symbol = holding.symbol, symbols.insert(symbol).inserted
                else { return nil }
                return LauncherItem("holding:\(id)", .holdings, title: symbol, detail: holding.name, icon: "category-TrendingUp")
            }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
            + open
            .map { LauncherItem("account:\($0.id)", .accounts, title: $0.name, icon: accountIcon($0.accountType)) }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        if selectedId == nil { selectFirst() }
    }

    /// What matches, under its heading, in the web's order.
    public var sections: [(section: LauncherItem.Section, items: [LauncherItem])] {
        let query = query.trimmingCharacters(in: .whitespaces)
        let all = actions + records
        let recent = recentIds.compactMap { id in
            all.first { $0.id == id }.map {
                LauncherItem("recent:\(id)", .recent, title: $0.title, detail: $0.detail, icon: $0.icon)
            }
        }
        let found = Dictionary(grouping: (recent + all).filter { $0.matches(query) }, by: \.section)
        return LauncherItem.Section.allCases.compactMap { section in
            found[section].map { (section, $0) }
        }
    }

    public var selected: LauncherItem? {
        sections.lazy.flatMap(\.items).first { $0.id == self.selectedId }
    }

    public func select(_ item: LauncherItem) {
        selectedId = item.id
    }

    /// Moves the selection to the next or previous row, stopping at the ends.
    public func moveSelection(by step: Int) {
        let items = sections.flatMap(\.items)
        guard !items.isEmpty else { return }
        let current = items.firstIndex { $0.id == selectedId } ?? 0
        selectedId = items[min(max(current + step, 0), items.count - 1)].id
    }

    /// Keeps a pick that leads somewhere for the next time.
    public func remember(_ item: LauncherItem) {
        recentIds = Array(([item.source] + recentIds.filter { $0 != item.source }).prefix(Self.recentLimit))
        defaults.set(recentIds, forKey: Self.recentKey)
    }

    private func selectFirst() {
        selectedId = sections.first?.items.first?.id
    }
}
