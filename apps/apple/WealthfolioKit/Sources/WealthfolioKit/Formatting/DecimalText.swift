import Foundation

/// A decimal as the user reads and types it, with every digit kept.
///
/// Follows the web's `parseLocalizedDecimalString`
/// (packages/ui/src/lib/formatting.ts): the locale's separators, its own
/// digits or Latin ones, and grouping only where the locale puts it. Text
/// that is not wholly a number is refused instead of read up to its first
/// odd character. Nothing is calculated here.
public enum DecimalText {
    public enum Entry: Equatable, Sendable {
        /// Nothing typed: no value.
        case blank
        /// Not a number as it stands.
        case invalid
        case value(Decimal)
    }

    /// `Decimal` holds 38 digits; more would be rounded without a word.
    private static let maxDigits = 38

    /// Every digit of `value`, ungrouped, in the locale's digits.
    public static func string(_ value: Decimal, locale: Locale) -> String {
        value.formatted(.number.grouping(.never).precision(.fractionLength(0...maxDigits)).locale(locale))
    }

    public static func parse(_ text: String, locale: Locale) -> Entry {
        var hasOtherDigits = false
        var characters: [Character] = []
        for scalar in text.precomposedStringWithCompatibilityMapping.unicodeScalars {
            if isDirectionMark(scalar) { continue }
            if scalar.properties.numericType == .decimal, let digit = scalar.properties.numericValue {
                if !scalar.isASCII { hasOtherDigits = true }
                characters.append(Character(String(Int(digit))))
            } else {
                characters.append(Character(scalar))
            }
        }
        var body = String(characters).trimmingCharacters(in: .whitespacesAndNewlines)
        if body.isEmpty { return .blank }

        // Latin digits in a locale with digits of its own (ar-EG) take Latin
        // separators, as that locale writes them.
        let symbols = Symbols(locale: hasOtherDigits ? locale : latinDigits(locale))

        var negative = false
        if let sign = body.first, "+-\u{2212}".contains(sign) {
            negative = sign != "+"
            body.removeFirst()
        }
        body = body
            .replacingOccurrences(of: "\u{066B}", with: symbols.decimal)
            .replacingOccurrences(of: "\u{066C}", with: symbols.group)
        body = symbols.withOneGroupSpelling(body)

        let parts = body.components(separatedBy: symbols.decimal)
        guard parts.count <= 2 else { return .invalid }
        let fraction = parts.count == 2 ? parts[1] : ""
        guard fraction.allSatisfy(\.isASCIIDigit) else { return .invalid }
        guard let integer = symbols.ungrouped(parts[0]) else { return .invalid }
        guard !integer.isEmpty || !fraction.isEmpty else { return .invalid }
        guard integer.count + fraction.count <= maxDigits else { return .invalid }

        let invariant = (negative ? "-" : "") + (integer.isEmpty ? "0" : integer) + "." + (fraction.isEmpty ? "0" : fraction)
        guard let value = Decimal(string: invariant, locale: Locale(identifier: "en_US_POSIX")) else {
            return .invalid
        }
        return .value(value)
    }

    private static func isDirectionMark(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.value {
        case 0x061C, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x2069: true
        default: false
        }
    }

    private static func latinDigits(_ locale: Locale) -> Locale {
        let latin = Locale.NumberingSystem("latn")
        guard locale.numberingSystem != latin else { return locale }
        var components = Locale.Components(locale: locale)
        components.numberingSystem = latin
        return Locale(components: components)
    }

    /// A locale's separators and where it groups.
    private struct Symbols {
        let decimal: String
        let group: String
        /// Digits in the last group, and in the ones before it (two in en-IN).
        let lastGroup: Int
        let otherGroups: Int

        init(locale: Locale) {
            let formatter = NumberFormatter()
            formatter.locale = locale
            formatter.numberStyle = .decimal
            decimal = formatter.decimalSeparator ?? "."
            group = formatter.groupingSeparator ?? ""
            lastGroup = formatter.groupingSize > 0 ? formatter.groupingSize : 3
            otherGroups = formatter.secondaryGroupingSize > 0 ? formatter.secondaryGroupingSize : lastGroup
        }

        /// Spaces of any width and either apostrophe stand for the locale's
        /// own, when that is how it groups.
        func withOneGroupSpelling(_ text: String) -> String {
            guard let mark = group.unicodeScalars.first, group.unicodeScalars.count == 1 else { return text }
            let aliases: [Unicode.Scalar]
            if mark.properties.isWhitespace {
                aliases = [" ", "\u{00A0}", "\u{202F}", "\u{2009}"]
            } else if mark == "'" || mark == "\u{2019}" {
                aliases = ["'", "\u{2019}"]
            } else {
                return text
            }
            return String(String.UnicodeScalarView(text.unicodeScalars.map { aliases.contains($0) ? mark : $0 }))
        }

        /// The digits of an integer part, or nil when it is not one: other
        /// characters, or groups of sizes the locale does not write.
        func ungrouped(_ integer: String) -> String? {
            guard !group.isEmpty, integer.contains(group) else {
                return integer.allSatisfy(\.isASCIIDigit) ? integer : nil
            }
            let groups = integer.components(separatedBy: group)
            guard groups.allSatisfy({ !$0.isEmpty && $0.allSatisfy(\.isASCIIDigit) }) else { return nil }
            guard let first = groups.first, let last = groups.last, last.count == lastGroup else { return nil }
            guard first.count <= otherGroups, !first.hasPrefix("0") else { return nil }
            guard groups.dropFirst().dropLast().allSatisfy({ $0.count == otherGroups }) else { return nil }
            return groups.joined()
        }
    }
}

private extension Character {
    var isASCIIDigit: Bool { isASCII && isNumber }
}

/// What a decimal field shows and what it stands for.
///
/// It opens on the stored value with every digit, and only an edit by the
/// user changes anything: showing a value never writes one back.
public struct DecimalDraft: Equatable, Sendable {
    public private(set) var text: String
    public private(set) var entry: DecimalText.Entry

    public init(_ value: Decimal?, locale: Locale) {
        if let value {
            text = DecimalText.string(value, locale: locale)
            entry = .value(value)
        } else {
            text = ""
            entry = .blank
        }
    }

    public var isInvalid: Bool { entry == .invalid }

    /// Whether the draft stands for `value` (a blank one for none).
    public func holds(_ value: Decimal?) -> Bool {
        switch entry {
        case .blank: value == nil
        case .value(let own): own == value
        case .invalid: false
        }
    }

    /// The field's new text. Answers what it now stands for, or nil when the
    /// text is what was already shown.
    public mutating func type(_ newText: String, locale: Locale) -> DecimalText.Entry? {
        guard newText != text else { return nil }
        text = newText
        entry = DecimalText.parse(newText, locale: locale)
        return entry
    }
}
