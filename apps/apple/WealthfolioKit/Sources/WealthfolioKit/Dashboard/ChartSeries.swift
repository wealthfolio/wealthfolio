import Foundation

/// One day of a chart.
public struct ChartPoint: Identifiable, Equatable, Sendable {
    public let day: CalendarDay
    public let value: Decimal
    /// Money put in to date, where the series has it.
    public var netContribution: Decimal?
    /// Both sides of a net worth, where the series has them.
    public var assets: Decimal?
    public var liabilities: Decimal?
    public var id: Date { day.date }

    public init(
        day: CalendarDay,
        value: Decimal,
        netContribution: Decimal? = nil,
        assets: Decimal? = nil,
        liabilities: Decimal? = nil
    ) {
        self.day = day
        self.value = value
        self.netContribution = netContribution
        self.assets = assets
        self.liabilities = liabilities
    }
}

/// How a chart's vertical range follows its values.
public enum ChartScale: Equatable, Sendable {
    /// The values with an 8% margin.
    case fitted
    /// The dashboard's history chart (`history-chart-scale.ts`, fit-visible):
    /// `minSpan` keeps a quiet period from looking dramatic, and money put in
    /// is drawn when it widens the range by less than `contributionSpan`.
    case history(minSpan: Double, contributionSpan: Double?)
    /// The net worth chart: from 2% under the lowest value, on even steps.
    case netWorth
}

/// A chart's days, worked out once when they load rather than per redraw:
/// every day for reading values, fewer for drawing, and the vertical range.
public struct ChartSeries: Equatable, Sendable {
    /// What the chart draws. Days without a full value split it into segments.
    public struct Mark: Identifiable, Equatable, Sendable {
        public let date: Date
        public let value: Double
        public let contribution: Double?
        public let segment: Int
        /// The foot of the fill under the line.
        public internal(set) var base: Double = 0
        public var id: Date { date }
    }

    /// More marks than this draw the same line at any width the app has.
    static let maxMarks = 480

    public let points: [ChartPoint]
    public let marks: [Mark]
    public let range: ClosedRange<Double>
    /// The money put in fits the range, so its line can be drawn.
    public let showsContribution: Bool
    /// `nil` days were left out: their value was incomplete.
    public let hasGaps: Bool

    public static let empty = ChartSeries([])

    /// `days` in order; `nil` for a day whose value is incomplete.
    public init(_ days: [ChartPoint?], scale: ChartScale = .fitted) {
        var points: [ChartPoint] = []
        points.reserveCapacity(days.count)
        var segments: [[Mark]] = []
        var isOpen = false
        for day in days {
            guard let day else {
                isOpen = false
                continue
            }
            if !isOpen {
                segments.append([])
                isOpen = true
            }
            points.append(day)
            segments[segments.count - 1].append(
                Mark(
                    date: day.day.date,
                    value: day.value.double,
                    contribution: day.netContribution?.double,
                    segment: segments.count - 1
                )
            )
        }
        self.points = points
        hasGaps = points.count < days.count
        let all = segments.flatMap { $0 }
        (range, showsContribution) = Self.range(of: all, scale: scale)
        let total = all.count
        var marks = total <= Self.maxMarks
            ? all
            : segments.flatMap { Self.reduced($0, to: max(2, Self.maxMarks * $0.count / total)) }
        for index in marks.indices { marks[index].base = range.lowerBound }
        self.marks = marks
    }

    /// The lowest and highest day of each stretch, so no peak is lost, with
    /// the first and last day kept.
    static func reduced(_ marks: [Mark], to limit: Int) -> [Mark] {
        guard marks.count > limit, limit > 4 else { return marks }
        let buckets = (limit - 2) / 2
        let inner = marks.count - 2
        var kept = [marks[0]]
        kept.reserveCapacity(limit)
        for bucket in 0..<buckets {
            let start = 1 + bucket * inner / buckets
            let end = 1 + (bucket + 1) * inner / buckets
            guard start < end else { continue }
            var low = start
            var high = start
            for index in start..<end {
                if marks[index].value < marks[low].value { low = index }
                if marks[index].value > marks[high].value { high = index }
            }
            kept.append(marks[min(low, high)])
            if low != high { kept.append(marks[max(low, high)]) }
        }
        kept.append(marks[marks.count - 1])
        return kept
    }

    /// The day nearest to `date`.
    public func point(nearest date: Date) -> ChartPoint? {
        guard !points.isEmpty else { return nil }
        var low = 0
        var high = points.count
        while low < high {
            let middle = (low + high) / 2
            if points[middle].day.date < date { low = middle + 1 } else { high = middle }
        }
        let after = points[min(low, points.count - 1)]
        let before = points[max(0, low - 1)]
        return date.timeIntervalSince(before.day.date) <= after.day.date.timeIntervalSince(date) ? before : after
    }

    private static func range(of marks: [Mark], scale: ChartScale) -> (ClosedRange<Double>, Bool) {
        guard let first = marks.first else { return (0...1, false) }
        var low = first.value
        var high = first.value
        for mark in marks {
            low = min(low, mark.value)
            high = max(high, mark.value)
        }
        switch scale {
        case .fitted:
            let margin = max((high - low) * 0.08, abs(high) * 0.002, 0.0001)
            return ((low - margin)...(high + margin), false)
        case .netWorth:
            if low == high {
                let margin = max(abs(low) * 0.02, 1)
                return ((low - margin)...(high + margin), false)
            }
            return (stepped(low - abs(low) * 0.02, high), false)
        case .history(let minSpan, let contributionSpan):
            let own = historyRange(low: low, high: high, minSpan: minSpan)
            let contributions = marks.compactMap(\.contribution)
            guard contributions.count == marks.count,
                  let lowest = contributions.min(), let highest = contributions.max()
            else { return (own, false) }
            if own.contains(lowest), own.contains(highest) { return (own, true) }
            guard let contributionSpan else { return (own, false) }
            let both = historyRange(low: min(low, lowest), high: max(high, highest), minSpan: minSpan)
            let fits = both.upperBound - both.lowerBound
                <= (own.upperBound - own.lowerBound) * contributionSpan
            return fits ? (both, true) : (own, false)
        }
    }

    /// The range from `low` to `high` widened to four even steps, as the web's
    /// charts (Recharts) do where they are given no end of their own.
    public static func stepped(_ low: Double, _ high: Double) -> ClosedRange<Double> {
        guard low < high, (high - low).isFinite else { return low...max(low, high) }
        let steps = 4.0
        let rough = (high - low) / steps
        let digits = floor(log10(rough)) + 1
        let grain = pow(10, digits) * (digits == 1 ? 0.1 : 0.05)
        var count = (rough / grain).rounded(.up)
        while true {
            let step = count * grain
            var middle = 0.0
            if low > 0 || high < 0 {
                middle = (low + high) / 2
                middle -= middle.truncatingRemainder(dividingBy: step)
            }
            var below = ((middle - low) / step).rounded(.up)
            var above = ((high - middle) / step).rounded(.up)
            if below + above <= steps {
                if high > 0 { above = steps - below } else { below = steps - above }
                return (middle - below * step)...(middle + above * step)
            }
            count += 1
        }
    }

    private static func historyRange(low: Double, high: Double, minSpan: Double) -> ClosedRange<Double> {
        let (below, above) = (0.15, 0.04)
        let span = max((high - low) * (1 + below + above), abs((low + high) / 2) * minSpan, 0.01)
        let extra = span - (high - low)
        let bottom = low - extra * below / (below + above)
        if low >= 0, bottom < 0 { return 0...span }
        return bottom...(high + extra * above / (below + above))
    }
}

extension Decimal {
    /// For drawing and animation only; amounts stay decimals.
    public var double: Double { NSDecimalNumber(decimal: self).doubleValue }
}
