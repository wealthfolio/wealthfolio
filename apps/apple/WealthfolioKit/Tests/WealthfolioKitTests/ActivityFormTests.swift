import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

/// What the form sends back for an activity it edits.
@MainActor
@Suite struct ActivityFormTests {
    let newYork = TimeZone(identifier: "America/New_York") ?? .gmt

    private func form(amount: Decimal? = 1017) -> ActivityFormModel {
        let activity = ActivityRecord(
            id: "a1", accountId: "acc", accountName: "Brokerage", accountCurrency: "USD",
            assetId: "ACME", assetSymbol: "ACME", assetName: "Acme", instrumentType: nil,
            activityType: "BUY", subtype: nil, status: .posted,
            date: "2025-01-04T01:30:00+00:00",
            quantity: 10, unitPrice: 100, amount: amount, fee: 5, tax: nil,
            currency: "USD", fxRate: nil, needsReview: false, notes: nil
        )
        return ActivityFormModel(existing: activity, defaultAccount: nil, timeZone: newYork)
    }

    @Test func theDayIsTheOneTheSettingsTimezoneShows() {
        #expect(form().input(timeZone: newYork).activityDate == "2025-01-03")
    }

    @Test func aClearedFeeIsSentEmpty() {
        let form = form()
        form.fee = nil
        #expect(form.input(timeZone: newYork).fee == nil)
    }

    @Test func aTradeSendsItsTotalOnlyWhileItIsCustom() {
        let form = form()
        #expect(form.input(timeZone: newYork).amount == nil)
        form.hasCustomTotal = true
        #expect(form.input(timeZone: newYork).amount == 1017)
    }

    @Test func otherTypesSendTheirAmount() {
        let form = form()
        form.kind = .deposit
        #expect(form.input(timeZone: newYork).amount == 1017)
    }
}
