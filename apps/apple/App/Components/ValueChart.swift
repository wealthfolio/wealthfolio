import Charts
import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// One plotted point.
struct ChartPoint: Identifiable, Equatable {
    let day: CalendarDay
    let value: Decimal
    /// Money put in to date, where the series has it (valuation history).
    var netContribution: Decimal?
    var id: Date { day.date }
}

/// Line + area chart with scrubbing: drag to read a day's value, with a
/// selection haptic on each new day; on a Mac, hover shows the desktop's
/// tooltip with the day's value and net deposit. As on the web, the line takes the gain
/// color above zero and the loss color below it, over a fading wash, with no
/// axes unless asked for.
struct ValueChart: View {
    @Environment(AppModel.self) private var app
    let points: [ChartPoint]
    let format: (Decimal) -> String
    /// The tooltip's amounts on a Mac; `format` when not given.
    var tooltipFormat: ((Decimal) -> String)?
    var showsAxis = false
    /// One colour for the line, fill and marker, as the web's Net Worth
    /// chart has; nil for gain above zero and loss below.
    var color: Color?

    @State private var selectedDate: Date?

    private var selected: ChartPoint? {
        guard let selectedDate else { return nil }
        return points.min { abs($0.day.date.timeIntervalSince(selectedDate)) < abs($1.day.date.timeIntervalSince(selectedDate)) }
    }

    /// The plotted range, padded so the line does not touch the edges.
    private static func domain(_ values: [Double]) -> ClosedRange<Double> {
        let low = values.min() ?? 0
        let high = values.max() ?? 0
        let pad = max((high - low) * 0.08, abs(high) * 0.002, 0.0001)
        return (low - pad)...(high + pad)
    }

    /// Top-to-bottom: gain above zero, loss below.
    private func lineStyle(_ range: ClosedRange<Double>) -> LinearGradient {
        if let color {
            return LinearGradient(colors: [color], startPoint: .top, endPoint: .bottom)
        }
        let zero = range.upperBound <= 0 ? 0 : range.lowerBound >= 0 ? 1 : range.upperBound / (range.upperBound - range.lowerBound)
        return LinearGradient(
            stops: [
                .init(color: Theme.gain, location: 0),
                .init(color: Theme.gain, location: zero),
                .init(color: Theme.loss, location: zero),
                .init(color: Theme.loss, location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
    }


    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            #if !os(macOS)
            HStack {
                if let selected {
                    Text(app.hidesAmounts ? "" : format(selected.value)).font(.subheadline.weight(.semibold)).monospacedDigit()
                    Spacer()
                    Text(app.formatter.date(selected.day)).font(.caption).foregroundStyle(Theme.mutedForeground)
                }
            }
            .frame(height: 18)
            .padding(.horizontal, showsAxis ? 0 : Theme.pageInset)
            #endif
            chart
        }
    }

    private var chart: some View {
        // Worked out once per render, not per point: the mark builder below
        // runs for every point, and All has over a thousand.
        let values = points.map { NSDecimalNumber(decimal: $0.value).doubleValue }
        let range = Self.domain(values)
        let line = lineStyle(range)
        let fillColor = color ?? ((values.last ?? 0) < 0 ? Theme.loss : Theme.gain)
        let fill = LinearGradient(
            stops: [
                .init(color: fillColor.opacity(0.2), location: 0.05),
                .init(color: fillColor.opacity(0.12), location: 0.7),
                .init(color: fillColor.opacity(0), location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
        let selected = selected
        return Chart(Array(zip(points, values)), id: \.0.id) { point, value in
            AreaMark(
                x: .value("Date", point.day.date),
                yStart: .value("Base", range.lowerBound),
                yEnd: .value("Value", value)
            )
            .foregroundStyle(fill)
            .interpolationMethod(.monotone)
            LineMark(
                x: .value("Date", point.day.date),
                y: .value("Value", value)
            )
            .foregroundStyle(line)
            .lineStyle(StrokeStyle(lineWidth: 1.75, lineCap: .round, lineJoin: .round))
            .interpolationMethod(.monotone)
            if let selected, selected == point {
                RuleMark(x: .value("Date", point.day.date))
                    .foregroundStyle(Theme.border)
                PointMark(
                    x: .value("Date", point.day.date),
                    y: .value("Value", value)
                )
                .symbolSize(40)
                .foregroundStyle(color ?? (value < 0 ? Theme.loss : Theme.gain))
                #if os(macOS)
                .annotation(
                    position: .top,
                    spacing: 16,
                    overflowResolution: .init(x: .fit(to: .chart), y: .fit(to: .chart))
                ) {
                    ChartTooltip(point: point, format: tooltipFormat ?? format)
                }
                #endif
            }
        }
        #if os(macOS)
        .chartOverlay { proxy in
            GeometryReader { geometry in
                Rectangle()
                    .fill(.clear)
                    .contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let location):
                            let origin = proxy.plotFrame.map { geometry[$0].origin } ?? .zero
                            selectedDate = proxy.value(atX: location.x - origin.x, as: Date.self)
                        case .ended:
                            selectedDate = nil
                        }
                    }
            }
        }
        #else
        .chartXSelection(value: $selectedDate)
        #endif
        // Points are calendar days at UTC midnight: label them in UTC.
        .environment(\.timeZone, TimeZone(identifier: "UTC") ?? .gmt)
        .chartXAxis(.hidden)
        .chartYAxis {
            if showsAxis {
                AxisMarks(position: .trailing, values: .automatic(desiredCount: 4)) { value in
                    AxisGridLine().foregroundStyle(Theme.border)
                    AxisValueLabel {
                        if let number = value.as(Double.self) {
                            Text(app.hidesAmounts ? "" : format(Decimal(number)))
                                .foregroundStyle(Theme.mutedForeground)
                        }
                    }
                }
            }
        }
        .chartYScale(domain: range)
        .sensoryFeedback(.selection, trigger: selected?.day)
        // Time runs left to right in every language, as on the web.
        .environment(\.layoutDirection, .leftToRight)
        .frame(minHeight: 200)
        .accessibilityChartDescriptor(self)
    }
}

#if os(macOS)
/// The desktop chart's tooltip: the day, then its total value and net
/// deposit, each after a swatch of its line.
private struct ChartTooltip: View {
    @Environment(AppModel.self) private var app
    let point: ChartPoint
    let format: (Decimal) -> String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(app.formatter.date(point.day))
                .foregroundStyle(Theme.mutedForeground)
            row(L10n.t("common:component.total_value_label"), point.value, dashed: false)
            if let netContribution = point.netContribution {
                row(L10n.t("common:component.net_deposit_label"), netContribution, dashed: true)
            }
        }
        .font(.caption)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(Theme.card)
                .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
        }
        .overlay {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(Theme.border, lineWidth: 0.5)
        }
        .fixedSize()
    }

    private func row(_ label: String, _ value: Decimal, dashed: Bool) -> some View {
        HStack(spacing: 6) {
            Path { path in
                path.move(to: CGPoint(x: 0, y: 1))
                path.addLine(to: CGPoint(x: 12, y: 1))
            }
            .stroke(
                dashed ? Theme.mutedForeground : Theme.gain,
                style: StrokeStyle(lineWidth: 2, dash: dashed ? [3, 2] : [])
            )
            .frame(width: 12, height: 2)
            Text(verbatim: label)
                .foregroundStyle(Theme.mutedForeground)
            Spacer(minLength: 8)
            Text(verbatim: app.hidesAmounts ? ValueFormatter.maskedAmount : format(value))
                .fontWeight(.semibold)
                .monospacedDigit()
                .foregroundStyle(Theme.foreground)
        }
    }
}
#endif

extension ValueChart: AXChartDescriptorRepresentable {
    func makeChartDescriptor() -> AXChartDescriptor {
        let values = points.map { NSDecimalNumber(decimal: $0.value).doubleValue }
        let xAxis = AXCategoricalDataAxisDescriptor(
            title: L10n.t("native:date"),
            categoryOrder: points.map { app.formatter.date($0.day) }
        )
        let yAxis = AXNumericDataAxisDescriptor(
            title: L10n.t("native:market_value"),
            range: (values.min() ?? 0)...(values.max() ?? 0),
            gridlinePositions: []
        ) { format(Decimal($0)) }
        let series = AXDataSeriesDescriptor(
            name: L10n.t("native:market_value"),
            isContinuous: true,
            dataPoints: points.map { .init(x: app.formatter.date($0.day), y: NSDecimalNumber(decimal: $0.value).doubleValue) }
        )
        return AXChartDescriptor(title: nil, summary: nil, xAxis: xAxis, yAxis: yAxis, additionalAxes: [], series: [series])
    }
}

extension Array where Element == ValuationPoint {
    /// Complete days only: a day whose value is partial is left out, as the
    /// web chart draws it as unavailable.
    var chartPoints: [ChartPoint] {
        compactMap { point in
            guard point.valueStatus == .complete, let day = CalendarDay(point.date) else { return nil }
            return ChartPoint(day: day, value: point.totalValue, netContribution: point.netContribution)
        }
    }
}

extension Array where Element == ReturnPoint {
    var chartPoints: [ChartPoint] {
        compactMap { point in
            CalendarDay(point.date).map { ChartPoint(day: $0, value: point.value) }
        }
    }
}
