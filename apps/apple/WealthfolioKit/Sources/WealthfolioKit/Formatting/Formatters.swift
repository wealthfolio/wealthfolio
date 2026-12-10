import Foundation

/// How amounts, percentages and dates are written. Mirrors the web app's
/// `formatAmount` / `formatPercent` (packages/ui/src/lib/formatting.ts):
/// currency style with the currency's minor units, percentages from fractions
/// with two decimals, signs on gains. Values are never computed here.
public struct ValueFormatter: Sendable {
    public static let maskedAmount = "••••"

    public var locale: Locale
    public var hidesAmounts: Bool

    public init(locale: Locale = .current, hidesAmounts: Bool = false) {
        self.locale = locale
        self.hidesAmounts = hidesAmounts
    }

    /// Halves round away from zero, as `Intl.NumberFormat` does on the web
    /// (Foundation's default rounds them to even).
    static let rounding: FloatingPointRoundingRule = .toNearestOrAwayFromZero

    public func amount(_ value: Decimal?, currency: String) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return value.formatted(.currency(code: currency).rounded(rule: Self.rounding).locale(locale))
    }

    /// A gain or change: always signed, except zero.
    public func signedAmount(_ value: Decimal?, currency: String) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return value.formatted(
            .currency(code: currency)
                .rounded(rule: Self.rounding)
                .sign(strategy: .always(showZero: false))
                .locale(locale)
        )
    }

    /// Short form for chart axes ("$12K").
    public func compactAmount(_ value: Decimal, currency: String) -> String {
        if hidesAmounts { return Self.maskedAmount }
        return value.formatted(
            .currency(code: currency)
                .notation(.compactName)
                .precision(.significantDigits(1...3))
                .rounded(rule: Self.rounding)
                .locale(locale)
        )
    }

    /// `fraction` is 0.05 for 5%. Percentages are not hidden in privacy mode,
    /// as on the web.
    /// A signed amount without its currency, as the web shows gains beside
    /// a total that names it.
    public func signedNumber(_ value: Decimal?) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return value.formatted(
            .number
                .precision(.fractionLength(2))
                .rounded(rule: Self.rounding)
                .sign(strategy: .always(includingZero: false))
                .locale(locale)
        )
    }

    public func percent(_ fraction: Decimal?, signed: Bool = true) -> String {
        guard let fraction else { return "–" }
        let style = Decimal.FormatStyle.Percent(locale: locale)
            .precision(.fractionLength(2))
            .rounded(rule: Self.rounding)
        return fraction.formatted(signed ? style.sign(strategy: .always(includingZero: false)) : style)
    }

    public func quantity(_ value: Decimal) -> String {
        value.formatted(.number.precision(.fractionLength(0...8)).locale(locale))
    }

    /// A calendar day in the formatting region's conventions.
    public func date(_ day: CalendarDay?, style: Date.FormatStyle.DateStyle = .abbreviated) -> String {
        day?.formatted(style, locale: locale) ?? ""
    }
}

/// A calendar day as the core sends it (`YYYY-MM-DD`). Converted to a `Date`
/// at UTC midnight and always formatted in UTC, so a day never shifts with
/// the device timezone.
public struct CalendarDay: Hashable, Comparable, Sendable {
    public let date: Date

    private static let utc: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC") ?? .gmt
        return calendar
    }()

    public init?(_ iso: String) {
        let parts = iso.prefix(10).split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3,
              let date = Self.utc.date(
                  from: DateComponents(year: parts[0], month: parts[1], day: parts[2])
              )
        else { return nil }
        self.date = date
    }

    public init(date: Date, in timeZone: TimeZone = .current) {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let parts = calendar.dateComponents([.year, .month, .day], from: date)
        self.date = Self.utc.date(from: parts) ?? date
    }

    /// `YYYY-MM-DD`, for sending back to the core.
    public var isoString: String {
        let parts = Self.utc.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }

    public func formatted(_ style: Date.FormatStyle.DateStyle = .abbreviated, locale: Locale = .current) -> String {
        var format = Date.FormatStyle(date: style, time: .omitted).locale(locale)
        format.timeZone = Self.utc.timeZone
        return date.formatted(format)
    }

    /// Noon of this day in `timeZone`, for date pickers that show that zone.
    public func noon(in timeZone: TimeZone) -> Date {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        var parts = Self.utc.dateComponents([.year, .month, .day], from: date)
        parts.hour = 12
        return calendar.date(from: parts) ?? date
    }

    public static func < (lhs: CalendarDay, rhs: CalendarDay) -> Bool { lhs.date < rhs.date }
}

extension CalendarDay {
    /// The day of an RFC 3339 instant (activity dates) in `timeZone`.
    public init?(instant: String, in timeZone: TimeZone) {
        let parser = ISO8601DateFormatter()
        parser.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let date = parser.date(from: instant) ?? {
            parser.formatOptions = [.withInternetDateTime]
            return parser.date(from: instant)
        }()
        guard let date else {
            self.init(instant)
            return
        }
        self.init(date: date, in: timeZone)
    }
}
