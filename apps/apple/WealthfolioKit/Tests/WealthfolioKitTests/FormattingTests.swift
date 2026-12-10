import Foundation
import Testing
@testable import WealthfolioKit

@Suite struct FormattingTests {
    let formatter = ValueFormatter(locale: Locale(identifier: "en_US"))

    @Test func amountsUseTheCurrencyMinorUnits() {
        #expect(formatter.amount(Decimal(string: "1234.5"), currency: "USD") == "$1,234.50")
        #expect(formatter.amount(Decimal(string: "1234.5"), currency: "JPY") == "¥1,235")
        #expect(formatter.amount(nil, currency: "USD") == "–")
    }

    @Test func gainsAreSignedExceptZero() {
        #expect(formatter.signedAmount(Decimal(string: "12.3"), currency: "USD") == "+$12.30")
        #expect(formatter.signedAmount(Decimal(string: "-12.3"), currency: "USD") == "-$12.30")
        #expect(formatter.percent(Decimal(string: "0.0512")) == "+5.12%")
    }

    @Test func privacyModeMasksAmountsButNotPercentages() {
        let hidden = ValueFormatter(locale: Locale(identifier: "en_US"), hidesAmounts: true)
        #expect(hidden.amount(10, currency: "USD") == ValueFormatter.maskedAmount)
        #expect(hidden.signedAmount(10, currency: "USD") == ValueFormatter.maskedAmount)
        #expect(hidden.percent(Decimal(string: "0.1")) == "+10.00%")
    }

    @Test func calendarDaysRoundTripWithoutTimezoneShift() throws {
        let day = try #require(CalendarDay("2025-03-31"))
        #expect(day.isoString == "2025-03-31")
        let tokyo = try #require(TimeZone(identifier: "Asia/Tokyo"))
        let instant = try #require(CalendarDay(instant: "2025-03-31T20:00:00+00:00", in: tokyo))
        #expect(instant.isoString == "2025-04-01")
    }
}
