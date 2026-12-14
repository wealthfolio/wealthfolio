import Foundation
import Testing
@testable import WealthfolioKit

@MainActor
struct LauncherTests {
    private let defaults = UserDefaults(suiteName: "launcher-\(UUID().uuidString)")!

    private func model() -> LauncherModel {
        let model = LauncherModel(defaults: defaults)
        model.show(actions: [
            LauncherItem("add", .add, title: "Add transaction", keywords: ["buy"], icon: ""),
            LauncherItem("holdings", .navigation, title: "View Holdings", keywords: ["stocks"], icon: ""),
            LauncherItem("dark", .appearance, title: "Theme → Dark", icon: ""),
        ])
        return model
    }

    private func titles(_ model: LauncherModel) -> [String] {
        model.sections.flatMap(\.items).map(\.title)
    }

    @Test func searchesTitlesAndKeywordsInAnyCase() {
        let model = model()
        #expect(model.sections.map(\.section) == [.add, .navigation, .appearance])
        model.query = " STOCK"
        #expect(titles(model) == ["View Holdings"])
        model.query = "theme"
        #expect(titles(model) == ["Theme → Dark"])
        model.query = "nothing"
        #expect(titles(model).isEmpty)
        #expect(model.selected == nil)
    }

    @Test func arrowsMoveTheSelectionBetweenTheEnds() {
        let model = model()
        #expect(model.selectedId == "add")
        model.moveSelection(by: -1)
        #expect(model.selectedId == "add")
        model.moveSelection(by: 1)
        #expect(model.selectedId == "holdings")
        model.moveSelection(by: 5)
        #expect(model.selectedId == "dark")
    }

    @Test func keepsTheLastTwoPicksOnce() {
        let first = model()
        for id in ["add", "holdings", "dark", "holdings"] {
            first.remember(first.sections.flatMap(\.items).last { $0.source == id }!)
        }
        let reopened = model()
        #expect(reopened.sections.first?.section == .recent)
        #expect(reopened.sections.first?.items.map(\.source) == ["holdings", "dark"])
        #expect(reopened.selectedId == "recent:holdings")
    }

    @Test func anOnlyAddonPinsItselfUntilTheUserChooses() {
        let tracker = AddonPageLink(id: "a", addonId: "a", title: "Tracker", href: "/addon/a", order: 1)
        let other = AddonPageLink(id: "b", addonId: "b", title: "Other", href: "/addon/b", order: 2)
        var pins = AddonPins()
        pins.pinOnlyPage(of: [tracker, other])
        #expect(!pins.contains(tracker))
        pins.pinOnlyPage(of: [tracker])
        #expect(pins.contains(tracker))

        pins.set(tracker, pinned: false)
        pins = AddonPins(rawValue: pins.rawValue)
        pins.pinOnlyPage(of: [tracker])
        #expect(!pins.contains(tracker))
        pins.set(other, pinned: true)
        #expect(AddonPins(rawValue: pins.rawValue).contains(other))
    }
}
