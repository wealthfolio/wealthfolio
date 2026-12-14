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

    @Test func figuresKeepTheirSignInFrontWhereTheAppReadsRightToLeft() {
        let arabic = ValueFormatter(locale: Locale(identifier: "en_US"), isolatesFigures: true)
        #expect(arabic.signedNumber(Decimal(string: "12.3")) == "\u{2066}+12.30\u{2069}")
        #expect(arabic.percent(Decimal(string: "-0.0512")) == "\u{2066}-5.12%\u{2069}")
        #expect(arabic.attributedAmount(-5, currency: "USD").map { String($0.characters) } == "\u{2066}-$5.00\u{2069}")
        #expect(formatter.signedNumber(Decimal(string: "12.3")) == "+12.30")
    }

    @Test func calendarDaysRoundTripWithoutTimezoneShift() throws {
        let day = try #require(CalendarDay("2025-03-31"))
        #expect(day.isoString == "2025-03-31")
        let tokyo = try #require(TimeZone(identifier: "Asia/Tokyo"))
        let instant = try #require(CalendarDay(instant: "2025-03-31T20:00:00+00:00", in: tokyo))
        #expect(instant.isoString == "2025-04-01")
    }

    @Test func compactHeadlineKeepsOneDecimal() {
        let headline = formatter.attributedCompactAmount(1_123_456, currency: "USD")
        #expect(headline.map { String($0.characters) } == "$1.1M")
    }

    @Test func compactAmountsShortenAsTheWebDoes() {
        #expect(formatter.compactAmount(1_123_456, currency: "USD") == "$1.12M")
        #expect(formatter.compactAmount(Decimal(string: "39016.3"), currency: "USD") == "$39K")
        #expect(formatter.compactAmount(8_600, currency: "USD", signed: true) == "+$8.6K")
        #expect(formatter.compactAmount(0, currency: "USD", signed: true) == "$0")
        #expect(formatter.compactAmount(0, currency: "USD", signed: true, signsZero: true) == "+$0")
        #expect(formatter.compactAmount(-320, currency: "USD") == "-$320")
        let hidden = ValueFormatter(locale: Locale(identifier: "en_US"), hidesAmounts: true)
        #expect(hidden.compactAmount(10, currency: "USD") == ValueFormatter.maskedAmount)
        #expect(hidden.compactNumber(10) == ValueFormatter.maskedAmount)
        #expect(hidden.wholeAmount(10, currency: "USD") == ValueFormatter.maskedAmount)
        #expect(hidden.attributedAmount(10, currency: "USD") == nil)
    }
}
