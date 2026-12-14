import Foundation

/// The add-on pages kept in the sidebar itself; the others wait in its Add-ons
/// menu (`addon-navigation-pins.ts`). Kept per device, like the web app's.
public struct AddonPins: RawRepresentable, Equatable, Sendable {
    public static let storageKey = "sidebar.addonPins"

    private struct Stored: Codable, Equatable {
        var ids: [String] = []
        /// The user pinned or unpinned one, so nothing is pinned for them.
        var isChosen = false
    }

    private var stored: Stored

    public init() {
        stored = Stored()
    }

    public init(rawValue: String) {
        stored = (try? JSONDecoder().decode(Stored.self, from: Data(rawValue.utf8))) ?? Stored()
    }

    public var rawValue: String {
        (try? JSONEncoder().encode(stored)).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }

    public func contains(_ page: AddonPageLink) -> Bool {
        stored.ids.contains(page.id)
    }

    public mutating func set(_ page: AddonPageLink, pinned: Bool) {
        stored.isChosen = true
        stored.ids.removeAll { $0 == page.id }
        if pinned { stored.ids.append(page.id) }
    }

    /// An only add-on pins itself, until the user pins or unpins one.
    public mutating func pinOnlyPage(of pages: [AddonPageLink]) {
        guard !stored.isChosen, pages.count == 1, !contains(pages[0]) else { return }
        stored.ids.append(pages[0].id)
    }
}
