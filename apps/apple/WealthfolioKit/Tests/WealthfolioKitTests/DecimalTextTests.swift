import Foundation
import Testing
@testable import WealthfolioKit

/// A decimal field's text: nothing is lost showing a value, and only whole
/// numbers in the app's format are read back.
@Suite struct DecimalTextTests {
    private func number(_ text: String) -> Decimal {
        Decimal(string: text, locale: Locale(identifier: "en_US_POSIX")) ?? .nan
    }

    private let us = Locale(identifier: "en_US")
    private let canada = Locale(identifier: "fr_CA")
    private let egypt = Locale(identifier: "ar_EG")

    @Test(arguments: ["en_US", "fr_CA", "de_CH", "de_DE", "ar_EG", "en_IN"])
    func everyDigitSurvivesBeingShownAndReadBack(locale id: String) {
        let locale = Locale(identifier: id)
        for text in ["1.23456789", "0.000000012345678901234567", "123456789012345.123456789", "1000", "-0.5", "0"] {
            let value = number(text)
            #expect(DecimalText.parse(DecimalText.string(value, locale: locale), locale: locale) == .value(value))
        }
    }

    @Test func textIsShownUngrouped() {
        #expect(DecimalText.string(number("1234567.5"), locale: us) == "1234567.5")
        #expect(DecimalText.string(number("1234567.5"), locale: canada) == "1234567,5")
    }

    @Test func nothingTypedIsNoValue() {
        #expect(DecimalText.parse("", locale: us) == .blank)
        #expect(DecimalText.parse("  ", locale: us) == .blank)
    }

    /// Foundation reads these as 1, 1.2 and 12.
    @Test func textThatIsNotWhollyANumberIsRefused() {
        for text in ["1,25", "1.2.3", "12xyz", "-", ".", "1,2345", "0,123", "1 000", "1e3"] {
            #expect(DecimalText.parse(text, locale: us) == .invalid, "\(text)")
        }
    }

    @Test func theLocaleDecidesWhatACommaMeans() {
        #expect(DecimalText.parse("1,25", locale: canada) == .value(number("1.25")))
        #expect(DecimalText.parse("1.25", locale: canada) == .invalid)
        #expect(DecimalText.parse("1.25", locale: us) == .value(number("1.25")))
    }

    @Test func pastedGroupingIsReadWhereTheLocalePutsIt() {
        #expect(DecimalText.parse("1,234,567.89", locale: us) == .value(number("1234567.89")))
        #expect(DecimalText.parse("12,34,567.5", locale: Locale(identifier: "en_IN")) == .value(number("1234567.5")))
        #expect(DecimalText.parse("1,234,567.5", locale: Locale(identifier: "en_IN")) == .invalid)
        // A plain, a no-break and a narrow no-break space all group in French.
        for space in [" ", "\u{00A0}", "\u{202F}"] {
            #expect(DecimalText.parse("1\(space)234,5", locale: canada) == .value(number("1234.5")))
        }
        #expect(DecimalText.parse("1'234.5", locale: Locale(identifier: "de_CH")) == .value(number("1234.5")))
        #expect(DecimalText.parse("1\u{2019}234.5", locale: Locale(identifier: "de_CH")) == .value(number("1234.5")))
    }

    @Test func arabicAndLatinDigitsAreBothRead() {
        #expect(DecimalText.parse("١٢٣٫٤٥", locale: egypt) == .value(number("123.45")))
        #expect(DecimalText.parse("١٬٢٣٤٫٥", locale: egypt) == .value(number("1234.5")))
        // Latin digits take Latin separators there, as the locale writes them.
        #expect(DecimalText.parse("123.45", locale: egypt) == .value(number("123.45")))
        // An Arabic keyboard in an English format.
        #expect(DecimalText.parse("١٢٣٫٤٥", locale: us) == .value(number("123.45")))
    }

    @Test func aSignAndATrailingMarkAreAccepted() {
        #expect(DecimalText.parse("-0.5", locale: us) == .value(number("-0.5")))
        #expect(DecimalText.parse("\u{2212}0.5", locale: us) == .value(number("-0.5")))
        #expect(DecimalText.parse("12.", locale: us) == .value(12))
        #expect(DecimalText.parse(".5", locale: us) == .value(number("0.5")))
    }

    @Test func moreDigitsThanADecimalHoldsAreRefused() {
        #expect(DecimalText.parse(String(repeating: "9", count: 39), locale: us) == .invalid)
    }

    // The field itself: `DecimalDraft` is all the state it has.

    @Test func showingAValueWritesNothingBack() {
        var draft = DecimalDraft(number("1.23456789"), locale: us)
        #expect(draft.text == "1.23456789")
        // The text field reports its own text again, as it does on focus.
        #expect(draft.type(draft.text, locale: us) == nil)
        #expect(draft.holds(number("1.23456789")))
    }

    @Test func anEditIsReadAndBadTextKeepsNoValue() {
        var draft = DecimalDraft(10, locale: us)
        #expect(draft.type("10.5", locale: us) == .value(number("10.5")))
        #expect(draft.type("10.5x", locale: us) == .invalid)
        #expect(draft.isInvalid)
        #expect(draft.type("", locale: us) == .blank)
        #expect(draft.holds(nil))
    }
}
