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
/// selection haptic on each new day.
struct ValueChart: View {
    @Environment(AppModel.self) private var app
    let points: [ChartPoint]
    let format: (Decimal) -> String
    var tint: Color = .accentColor

    @State private var selectedDate: Date?

    private var selected: ChartPoint? {
        guard let selectedDate else { return nil }
        return points.min { abs($0.day.date.timeIntervalSince(selectedDate)) < abs($1.day.date.timeIntervalSince(selectedDate)) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let selected {
                HStack {
                    Text(format(selected.value)).font(.headline).monospacedDigit()
                    Spacer()
                    Text(selected.day.formatted()).font(.caption).foregroundStyle(.secondary)
                }
            }
            Chart(points) { point in
                AreaMark(
                    x: .value("Date", point.day.date),
                    y: .value("Value", NSDecimalNumber(decimal: point.value).doubleValue)
                )
                .foregroundStyle(tint.opacity(0.15).gradient)
                .interpolationMethod(.monotone)
                LineMark(
                    x: .value("Date", point.day.date),
                    y: .value("Value", NSDecimalNumber(decimal: point.value).doubleValue)
                )
                .foregroundStyle(tint)
                .interpolationMethod(.monotone)
                if let selected, selected == point {
                    RuleMark(x: .value("Date", point.day.date))
                        .foregroundStyle(.secondary.opacity(0.5))
                    PointMark(
                        x: .value("Date", point.day.date),
                        y: .value("Value", NSDecimalNumber(decimal: point.value).doubleValue)
                    )
                    .foregroundStyle(tint)
                }
            }
            .chartXSelection(value: $selectedDate)
            // Points are calendar days at UTC midnight: label them in UTC.
            .environment(\.timeZone, TimeZone(identifier: "UTC") ?? .gmt)
            .chartYAxis {
                AxisMarks(position: .trailing) { value in
                    AxisGridLine()
                    AxisValueLabel {
                        if let number = value.as(Double.self) {
                            Text(app.hidesAmounts ? "" : format(Decimal(number)))
                        }
                    }
                }
            }
            .chartYScale(domain: .automatic(includesZero: false))
            .sensoryFeedback(.selection, trigger: selected?.day)
            .frame(minHeight: 200)
            .accessibilityChartDescriptor(self)
        }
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
