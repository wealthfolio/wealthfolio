import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// On the real core, with an empty database in a folder of its own: an
/// activity opened in the form and saved keeps every number it was not asked
/// to change.
@MainActor
@Suite struct ActivityEditRoundTripTests {
    private let core: WealthfolioCore

    init() async throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let config = CoreConfig(
            dataDir: directory.path, appIdentifier: "com.teymz.wealthfolio.tests",
            profileId: nil, password: nil, folderDatabase: true, marketDataEnabled: false
        )
        core = try await Task.detached { try WealthfolioCore.open(config: config) }.value
    }

    private func number(_ text: String) -> Decimal {
        Decimal(string: text, locale: Locale(identifier: "en_US_POSIX")) ?? .nan
    }

    @Test(arguments: ["en_US", "fr_CA", "ar_EG"])
    func editingOnlyTheNotesKeepsEveryNumberAndTheTime(locale id: String) async throws {
        let locale = Locale(identifier: id)
        let timeZone = TimeZone(identifier: try await core.getSettings().timezone) ?? .gmt
        let account = try await core.createAccount(input: AccountInput(
            name: "Brokerage", accountType: "SECURITIES", group: nil, currency: "USD",
            isDefault: true, isActive: true, isArchived: false, trackingMode: .transactions, accountNumber: nil
        ))
        let id = try await core.createActivity(input: ActivityInput(
            accountId: account.id, activityType: "BUY", activityDate: "2025-01-03T15:45:30+00:00",
            asset: AssetSelection(symbol: "ACME", name: "Acme Corp", quoteCurrency: "USD", quoteMode: "MANUAL"),
            quantity: number("1.23456789"), unitPrice: number("98.7654321"),
            amount: number("125.12345678"), fee: number("0.00012345"), currency: "USD"
        ))
        let stored = try #require(try await core.getActivity(activityId: id))
        #expect(stored.quantity == number("1.23456789"))

        let form = ActivityFormModel(existing: stored, defaultAccount: nil, timeZone: timeZone)
        await form.loadTotal(core: core, timeZone: timeZone)
        #expect(form.hasCustomTotal)
        // Each number field opens on its value and reports its own text, as
        // a text field does when it takes focus. None of that is an edit.
        for value in [form.quantity, form.unitPrice, form.amount, form.fee] {
            var draft = DecimalDraft(value, locale: locale)
            #expect(draft.type(draft.text, locale: locale) == nil)
            #expect(DecimalText.parse(draft.text, locale: locale) == value.map(DecimalText.Entry.value))
        }
        form.notes = "Checked"
        #expect(await form.save(core: core, timeZone: timeZone))

        let saved = try #require(try await core.getActivity(activityId: id))
        #expect(saved.notes == "Checked")
        #expect(saved.quantity == number("1.23456789"))
        #expect(saved.unitPrice == number("98.7654321"))
        #expect(saved.amount == number("125.12345678"))
        #expect(saved.fee == number("0.00012345"))
        #expect(saved.date == stored.date)
    }

    @Test func aFieldLeftWithBadTextKeepsSaveOff() {
        let form = ActivityFormModel(existing: Fixtures.activity("a"), defaultAccount: nil, timeZone: .gmt)
        #expect(form.canSave)
        form.invalidFields.insert(.fee)
        #expect(!form.canSave)
        form.invalidFields.remove(.fee)
        #expect(form.canSave)
    }
}
