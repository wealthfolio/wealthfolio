import Foundation

/// How amounts, percentages and dates are written. Mirrors the web app's
/// `formatAmount` / `formatPercent` (packages/ui/src/lib/formatting.ts):
/// currency style with the currency's minor units, percentages from fractions
/// with two decimals, signs on gains. Values are never computed here.
public struct ValueFormatter: Sendable {
    public static let maskedAmount = "••••"

    public var locale: Locale
    public var hidesAmounts: Bool
    /// On while the app reads right to left: figures keep their own left to
    /// right order, so a sign stays in front ("+1.44%", not "1.44%+"). As the
    /// web's `isolateFormatting` does.
    public var isolatesFigures: Bool

    public init(locale: Locale = .current, hidesAmounts: Bool = false, isolatesFigures: Bool = false) {
        self.locale = locale
        self.hidesAmounts = hidesAmounts
        self.isolatesFigures = isolatesFigures
    }

    private func isolated(_ text: String) -> String {
        isolatesFigures ? "\u{2066}\(text)\u{2069}" : text
    }

    private func isolated(_ text: AttributedString) -> AttributedString {
        isolatesFigures ? AttributedString("\u{2066}") + text + AttributedString("\u{2069}") : text
    }

    /// Halves round away from zero, as `Intl.NumberFormat` does on the web
    /// (Foundation's default rounds them to even).
    static let rounding: FloatingPointRoundingRule = .toNearestOrAwayFromZero

    public func amount(_ value: Decimal?, currency: String) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return isolated(value.formatted(.currency(code: currency).rounded(rule: Self.rounding).locale(locale)))
    }

    /// A gain or change: always signed, except zero.
    public func signedAmount(_ value: Decimal?, currency: String) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return isolated(value.formatted(
            .currency(code: currency)
                .rounded(rule: Self.rounding)
                .sign(strategy: .always(showZero: false))
                .locale(locale)
        ))
    }

    /// The amount with its parts marked, so a large figure can draw its
    /// decimals quieter; `nil` when there is nothing to mark.
    public func attributedAmount(_ value: Decimal?, currency: String) -> AttributedString? {
        guard let value, !hidesAmounts else { return nil }
        return isolated(value.formatted(
            Decimal.FormatStyle.Currency(code: currency, locale: locale).rounded(rule: Self.rounding).attributed
        ))
    }

    /// A headline in short form with at most one decimal ("$1.1M"), marked up
    /// like `attributedAmount`.
    public func attributedCompactAmount(_ value: Decimal?, currency: String) -> AttributedString? {
        guard let value, !hidesAmounts else { return nil }
        return isolated(value.formatted(
            Decimal.FormatStyle.Currency(code: currency, locale: locale)
                .notation(.compactName)
                .precision(.fractionLength(0...1))
                .rounded(rule: Self.rounding)
                .attributed
        ))
    }

    /// Short form ("$12.3K", "$1.56M"), with the web's decimals: none under a
    /// thousand or from 100K, one between them, two from a million.
    /// `signsZero` writes "+$0" as well, as the cash flow figures do.
    public func compactAmount(
        _ value: Decimal?, currency: String, signed: Bool = false, signsZero: Bool = false
    ) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        let style = Decimal.FormatStyle.Currency(code: currency, locale: locale)
            .notation(.compactName)
            .precision(.fractionLength(0...Self.compactDigits(value)))
            .rounded(rule: Self.rounding)
        return isolated(value.formatted(signed ? style.sign(strategy: .always(showZero: signsZero)) : style))
    }

    /// Short form without the currency, for rows under a total that names it.
    public func compactNumber(_ value: Decimal, signed: Bool = false) -> String {
        if hidesAmounts { return Self.maskedAmount }
        let style = Decimal.FormatStyle(locale: locale)
            .notation(.compactName)
            .precision(.fractionLength(0...Self.compactDigits(value)))
            .rounded(rule: Self.rounding)
        return isolated(value.formatted(signed ? style.sign(strategy: .always(includingZero: false)) : style))
    }

    private static func compactDigits(_ value: Decimal) -> Int {
        switch abs(value) {
        case 1_000_000...: 2
        case 100_000...: 0
        case 1_000...: 1
        default: 0
        }
    }

    /// Without decimals, for a figure read at a glance ("$1,124,244").
    public func wholeAmount(_ value: Decimal?, currency: String) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return isolated(value.formatted(
            .currency(code: currency).precision(.fractionLength(0)).rounded(rule: Self.rounding).locale(locale)
        ))
    }

    /// A signed amount without its currency, as the web shows gains beside
    /// a total that names it.
    public func signedNumber(_ value: Decimal?) -> String {
        guard let value else { return "–" }
        if hidesAmounts { return Self.maskedAmount }
        return isolated(value.formatted(
            .number
                .precision(.fractionLength(2))
                .rounded(rule: Self.rounding)
                .sign(strategy: .always(includingZero: false))
                .locale(locale)
        ))
    }

    /// `fraction` is 0.05 for 5%. Percentages are not hidden in privacy mode,
    /// as on the web.
    public func percent(_ fraction: Decimal?, signed: Bool = true, digits: Int = 2) -> String {
        guard let fraction else { return "–" }
        let style = Decimal.FormatStyle.Percent(locale: locale)
            .precision(.fractionLength(digits))
            .rounded(rule: Self.rounding)
        return isolated(fraction.formatted(signed ? style.sign(strategy: .always(includingZero: false)) : style))
    }

    /// A multiple ("1.4"), for "1.4× your average".
    public func multiple(_ value: Decimal, digits: Int = 1) -> String {
        isolated(value.formatted(
            .number.precision(.fractionLength(0...digits)).rounded(rule: Self.rounding).locale(locale)
        ))
    }

    /// The change of a net worth row: past 1,000% it reads as a multiple
    /// ("12×"), from 100% without decimals.
    public func changeRatio(_ ratio: Decimal) -> String {
        let size = abs(ratio)
        guard size >= 10 else { return percent(size, signed: false, digits: size >= 1 ? 0 : 1) }
        let times = (1 + size).formatted(
            .number.notation(.compactName).precision(.fractionLength(0...1)).rounded(rule: Self.rounding)
                .locale(locale)
        )
        return isolated("\(times)×")
    }

    public func quantity(_ value: Decimal) -> String {
        isolated(value.formatted(.number.precision(.fractionLength(0...8)).locale(locale)))
    }

    /// "Sep 14 – Dec 14, 2026".
    public func dates(from: CalendarDay, to: CalendarDay) -> String {
        guard from < to else { return date(from) }
        var style = Date.IntervalFormatStyle(date: .abbreviated, time: .omitted, locale: locale)
        style.timeZone = .gmt
        return isolated((from.date..<to.date).formatted(style))
    }

    /// Two days without their year, the month once when they share it
    /// ("Sep 24 — 28"), as the web's event card writes them.
    public func shortDates(from: CalendarDay, to: CalendarDay) -> String {
        let day = Date.FormatStyle.dateTime.month(.abbreviated).day()
        let sameMonth = from.isoString.prefix(7) == to.isoString.prefix(7)
        return isolated("\(date(from, parts: day)) — \(date(to, parts: sameMonth ? .dateTime.day() : day))")
    }

    /// A moment the core reports, in the settings timezone.
    public func dateTime(instant: String, in timeZone: TimeZone) -> String? {
        let parsed = (try? Date(instant, strategy: .iso8601.year().month().day().time(includingFractionalSeconds: true)))
            ?? (try? Date(instant, strategy: .iso8601))
        guard let parsed else { return nil }
        var style = Date.FormatStyle(date: .abbreviated, time: .shortened, locale: locale)
        style.timeZone = timeZone
        return isolated(parsed.formatted(style))
    }

    /// A day written from a template of its parts, such as month and day.
    public func date(_ day: CalendarDay, parts: Date.FormatStyle) -> String {
        var style = parts.locale(locale)
        style.timeZone = .gmt
        return day.date.formatted(style)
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

    public var previous: CalendarDay {
        CalendarDay(date: date.addingTimeInterval(-86_400), in: Self.utc.timeZone)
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
