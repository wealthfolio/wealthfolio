import Charts
import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// One plotted point.
struct ChartPoint: Identifiable, Equatable {
    let day: CalendarDay
    let value: Decimal
    var id: Date { day.date }
}

/// Line + area chart with scrubbing: drag to read a day's value, with a
/// selection haptic on each new day. As on the web, the line takes the gain
/// color above zero and the loss color below it, over a fading wash, with no
/// axes unless asked for.
struct ValueChart: View {
    @Environment(AppModel.self) private var app
    let points: [ChartPoint]
    let format: (Decimal) -> String
    var showsAxis = false

    @State private var selectedDate: Date?

    private var selected: ChartPoint? {
        guard let selectedDate else { return nil }
        return points.min { abs($0.day.date.timeIntervalSince(selectedDate)) < abs($1.day.date.timeIntervalSince(selectedDate)) }
    }

    private var values: [Double] { points.map { NSDecimalNumber(decimal: $0.value).doubleValue } }

    /// The plotted range, padded so the line does not touch the edges.
    private var domain: ClosedRange<Double> {
        let low = values.min() ?? 0
        let high = values.max() ?? 0
        let pad = max((high - low) * 0.08, abs(high) * 0.002, 0.0001)
        return (low - pad)...(high + pad)
    }

    /// Top-to-bottom: gain above zero, loss below.
    private var lineStyle: LinearGradient {
        let range = domain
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

    private var fillColor: Color { (values.last ?? 0) < 0 ? Theme.loss : Theme.gain }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                if let selected {
                    Text(app.hidesAmounts ? "" : format(selected.value)).font(.subheadline.weight(.semibold)).monospacedDigit()
                    Spacer()
                    Text(selected.day.formatted()).font(.caption).foregroundStyle(Theme.mutedForeground)
                }
            }
            .frame(height: 18)
            .padding(.horizontal, showsAxis ? 0 : Theme.pageInset)
            chart
        }
    }

    private var chart: some View {
        let range = domain
        return Chart(points) { point in
            let value = NSDecimalNumber(decimal: point.value).doubleValue
            AreaMark(
                x: .value("Date", point.day.date),
                yStart: .value("Base", range.lowerBound),
                yEnd: .value("Value", value)
            )
            .foregroundStyle(
                LinearGradient(
                    stops: [
                        .init(color: fillColor.opacity(0.2), location: 0.05),
                        .init(color: fillColor.opacity(0.12), location: 0.7),
                        .init(color: fillColor.opacity(0), location: 1),
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                )
            )
            .interpolationMethod(.monotone)
            LineMark(
                x: .value("Date", point.day.date),
                y: .value("Value", value)
            )
            .foregroundStyle(lineStyle)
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
                .foregroundStyle(value < 0 ? Theme.loss : Theme.gain)
            }
        }
        .chartXSelection(value: $selectedDate)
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

extension ValueChart: AXChartDescriptorRepresentable {
    func makeChartDescriptor() -> AXChartDescriptor {
        let values = points.map { NSDecimalNumber(decimal: $0.value).doubleValue }
        let xAxis = AXCategoricalDataAxisDescriptor(
            title: L10n.t("native:date"),
            categoryOrder: points.map { $0.day.formatted() }
        )
        let yAxis = AXNumericDataAxisDescriptor(
            title: L10n.t("native:market_value"),
            range: (values.min() ?? 0)...(values.max() ?? 0),
            gridlinePositions: []
        ) { format(Decimal($0)) }
        let series = AXDataSeriesDescriptor(
            name: L10n.t("native:market_value"),
            isContinuous: true,
            dataPoints: points.map { .init(x: $0.day.formatted(), y: NSDecimalNumber(decimal: $0.value).doubleValue) }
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
            return ChartPoint(day: day, value: point.totalValue)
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
