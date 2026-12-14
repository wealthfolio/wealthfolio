import Charts
import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Line + area chart read by touch: hold and drag, or hover with a pointer,
/// to see a day's value in a tooltip, with a selection haptic on each new
/// day. No axes unless asked for, as on the web.
///
/// Reading a day redraws only the marker and the tooltip over the chart, not
/// its marks.
struct ValueChart: View {
    @Environment(AppModel.self) private var app
    @Environment(\.layoutDirection) private var layoutDirection
    private let series: ChartSeries
    private let format: (Decimal) -> String
    private let showsAxis: Bool
    /// One colour for the line, fill and marker; nil for gain above zero and
    /// loss below.
    private let color: Color?
    /// What VoiceOver calls the line.
    private let title: String?

    init(
        series: ChartSeries,
        title: String? = nil,
        color: Color? = nil,
        showsAxis: Bool = false,
        format: @escaping (Decimal) -> String
    ) {
        self.series = series
        self.title = title
        self.color = color
        self.showsAxis = showsAxis
        self.format = format
    }

    init(points: [ChartPoint], format: @escaping (Decimal) -> String, showsAxis: Bool = false, color: Color? = nil) {
        self.init(series: ChartSeries(points), color: color, showsAxis: showsAxis, format: format)
    }

    private var fillColor: Color {
        color ?? ((series.marks.last?.value ?? 0) < 0 ? Theme.loss : Theme.gain)
    }

    /// Top to bottom: gain above zero, loss below.
    private var lineStyle: LinearGradient {
        if let color {
            return LinearGradient(colors: [color, color], startPoint: .top, endPoint: .bottom)
        }
        let (low, high) = (series.range.lowerBound, series.range.upperBound)
        let zero = high <= 0 ? 0 : low >= 0 ? 1 : high / (high - low)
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

    private var fillStyle: LinearGradient {
        LinearGradient(
            stops: [
                .init(color: fillColor.opacity(0.2), location: 0.05),
                .init(color: fillColor.opacity(0.12), location: 0.7),
                .init(color: fillColor.opacity(0), location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
    }

    private var crossesZero: Bool {
        color != nil && series.range.upperBound > 0 && series.marks.contains { $0.value < 0 }
    }

    var body: some View {
        // One plot per chart rather than a mark per day: Swift Charts lays
        // the whole series out in a single pass.
        Chart {
            AreaPlot(
                series.marks,
                x: .value("Date", \.date),
                yStart: .value("Base", \.base),
                yEnd: .value("Value", \.value),
                series: .value("Segment", \.segment)
            )
            .interpolationMethod(.monotone)
            .foregroundStyle(fillStyle)
            .alignsMarkStylesWithPlotArea()

            LinePlot(
                series.marks,
                x: .value("Date", \.date),
                y: .value("Value", \.value),
                series: .value("Segment", \.segment)
            )
            .interpolationMethod(.monotone)
            .lineStyle(StrokeStyle(lineWidth: 1.25, lineCap: .round, lineJoin: .round))
            .foregroundStyle(lineStyle)
            .alignsMarkStylesWithPlotArea()

            if crossesZero {
                RuleMark(y: .value("Value", 0))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 4]))
                    .foregroundStyle(Theme.mutedForeground.opacity(0.4))
            }
        }
        // Points are calendar days at UTC midnight: label them in UTC.
        .environment(\.timeZone, .gmt)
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
        .chartYScale(domain: series.range)
        .chartLegend(.hidden)
        .chartOverlay { proxy in
            ChartReader(series: series, proxy: proxy, color: color, format: format, textDirection: layoutDirection)
        }
        // Time runs left to right in every language, as on the web.
        .environment(\.layoutDirection, .leftToRight)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title ?? L10n.t("native:market_value"))
        .accessibilityValue(accessibilityValue)
        .accessibilityChartDescriptor(self)
    }

    /// The first and last day in words, for those who do not open the chart.
    private var accessibilityValue: String {
        guard let first = series.points.first, let last = series.points.last, first != last else { return "" }
        return L10n.t(
            "native:chart_summary",
            format(first.value), app.formatter.date(first.day), format(last.value), app.formatter.date(last.day)
        )
    }
}

/// The day under the finger or pointer: a rule, a marker, the money put in
/// up to then as a dashed line, and a tooltip.
private struct ChartReader: View {
    let series: ChartSeries
    let proxy: ChartProxy
    let color: Color?
    let format: (Decimal) -> String
    let textDirection: LayoutDirection
    @State private var selected: ChartPoint?
    @State private var tooltipWidth: CGFloat = 0

    var body: some View {
        GeometryReader { geometry in
            let plot = proxy.plotFrame.map { geometry[$0] } ?? .zero
            ZStack(alignment: .topLeading) {
                Rectangle()
                    .fill(.clear)
                    .contentShape(Rectangle())
                    .chartReading { location in
                        let point = location.flatMap { location in
                            proxy.value(atX: location.x - plot.minX, as: Date.self)
                        }.flatMap(series.point(nearest:))
                        if point != selected { selected = point }
                    }
                if let selected {
                    if series.showsContribution {
                        ContributionLine(series: series, proxy: proxy)
                            .offset(x: plot.minX, y: plot.minY)
                            .allowsHitTesting(false)
                    }
                    reading(selected, plot: plot, width: geometry.size.width)
                        .allowsHitTesting(false)
                }
            }
        }
        .sensoryFeedback(.selection, trigger: selected?.day) { _, day in day != nil }
    }

    @ViewBuilder private func reading(_ point: ChartPoint, plot: CGRect, width: CGFloat) -> some View {
        let value = point.value.double
        if let x = proxy.position(forX: point.day.date), let y = proxy.position(forY: value) {
            let line = color ?? (value < 0 ? Theme.loss : Theme.gain)
            Rectangle()
                .fill(Theme.mutedForeground.opacity(0.35))
                .frame(width: 1, height: plot.height)
                .offset(x: plot.minX + x - 0.5, y: plot.minY)
            Circle()
                .fill(line)
                .overlay(Circle().strokeBorder(Theme.card, lineWidth: 1.5))
                .frame(width: 10, height: 10)
                .offset(x: plot.minX + x - 5, y: plot.minY + y - 5)
            ChartTooltip(point: point, color: line, format: format)
                .environment(\.layoutDirection, textDirection)
                .fixedSize()
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { tooltipWidth = $0 }
                // Beside the finger, on the side with room.
                .offset(
                    x: tooltipX(at: plot.minX + x, width: width),
                    y: plot.minY + (y < plot.height / 2 ? plot.height / 2 : 4)
                )
                .opacity(tooltipWidth == 0 ? 0 : 1)
        }
    }

    private func tooltipX(at x: CGFloat, width: CGFloat) -> CGFloat {
        let gap: CGFloat = 14
        let x = x + gap + tooltipWidth <= width - 8 ? x + gap : x - gap - tooltipWidth
        return min(max(8, x), max(8, width - tooltipWidth - 8))
    }
}

private struct ContributionLine: View {
    let series: ChartSeries
    let proxy: ChartProxy

    var body: some View {
        Path { path in
            var segment = -1
            for mark in series.marks {
                guard let contribution = mark.contribution,
                      let x = proxy.position(forX: mark.date), let y = proxy.position(forY: contribution)
                else { continue }
                if mark.segment == segment {
                    path.addLine(to: CGPoint(x: x, y: y))
                } else {
                    path.move(to: CGPoint(x: x, y: y))
                    segment = mark.segment
                }
            }
        }
        .stroke(Theme.mutedForeground.opacity(0.8), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
    }
}

/// The day, then its figures, each after a swatch of its line.
private struct ChartTooltip: View {
    @Environment(AppModel.self) private var app
    let point: ChartPoint
    let color: Color
    let format: (Decimal) -> String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(app.formatter.date(point.day))
                .foregroundStyle(Theme.mutedForeground)
            if let assets = point.assets, let liabilities = point.liabilities {
                row(L10n.t("insights:networth.chart.net_worth_label"), point.value, color)
                if liabilities > 0 {
                    row(L10n.t("insights:networth.chart.assets_label"), assets, Theme.success)
                    row(L10n.t("insights:networth.chart.liabilities_label"), liabilities, Theme.destructive)
                }
            } else if let netContribution = point.netContribution {
                row(L10n.t("common:component.total_value_label"), point.value, color)
                row(L10n.t("common:component.net_deposit_label"), netContribution, nil)
            } else {
                Text(verbatim: format(point.value))
                    .fontWeight(.semibold)
                    .monospacedDigit()
                    .foregroundStyle(Theme.foreground)
            }
        }
        .font(Theme.textXS)
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .tooltipSurface()
    }

    /// `color` nil draws the dashed swatch of the money put in.
    private func row(_ label: String, _ value: Decimal, _ color: Color?) -> some View {
        HStack(spacing: 6) {
            Path { path in
                path.move(to: CGPoint(x: 0, y: 1))
                path.addLine(to: CGPoint(x: 12, y: 1))
            }
            .stroke(
                color ?? Theme.mutedForeground,
                style: StrokeStyle(lineWidth: 2, dash: color == nil ? [3, 2] : [])
            )
            .frame(width: 12, height: 2)
            Text(verbatim: label)
                .foregroundStyle(Theme.mutedForeground)
            Spacer(minLength: 8)
            Text(verbatim: format(value))
                .fontWeight(.semibold)
                .monospacedDigit()
                .foregroundStyle(Theme.foreground)
        }
    }
}

extension View {
    /// The panel a chart's reading sits on.
    func tooltipSurface() -> some View {
        background {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(Theme.popover)
                .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
        }
        .overlay {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(Theme.border, lineWidth: 0.5)
        }
    }

    /// Reports where a chart is being read, and nil when it no longer is: a
    /// short hold then a drag by touch, so scrolling and page swipes still
    /// start on the chart, or the pointer over it.
    func chartReading(_ read: @escaping (CGPoint?) -> Void) -> some View {
        modifier(ChartReading(read: read))
    }
}

private struct ChartReading: ViewModifier {
    let read: (CGPoint?) -> Void

    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .gesture(HoldAndDrag(read: read))
            .onContinuousHover(perform: hover)
        #else
        content.onContinuousHover(perform: hover)
        #endif
    }

    private func hover(_ phase: HoverPhase) {
        switch phase {
        case .active(let location): read(location)
        case .ended: read(nil)
        }
    }
}

#if os(iOS)
/// UIKit's long press: it lets the scroll view and the pager go first, and
/// keeps the touch to itself once recognised.
private struct HoldAndDrag: UIGestureRecognizerRepresentable {
    let read: (CGPoint?) -> Void

    func makeUIGestureRecognizer(context: Context) -> UILongPressGestureRecognizer {
        let recognizer = UILongPressGestureRecognizer()
        recognizer.minimumPressDuration = 0.12
        return recognizer
    }

    func handleUIGestureRecognizerAction(_ recognizer: UILongPressGestureRecognizer, context: Context) {
        switch recognizer.state {
        case .began, .changed: read(context.converter.localLocation)
        default: read(nil)
        }
    }
}
#endif

extension ValueChart: @MainActor AXChartDescriptorRepresentable {
    func makeChartDescriptor() -> AXChartDescriptor {
        let marks = series.marks
        let days = marks.map { app.formatter.date(CalendarDay(date: $0.date, in: .gmt)) }
        let name = title ?? L10n.t("native:market_value")
        let xAxis = AXCategoricalDataAxisDescriptor(title: L10n.t("native:date"), categoryOrder: days)
        let yAxis = AXNumericDataAxisDescriptor(title: name, range: series.range, gridlinePositions: []) {
            format(Decimal($0))
        }
        return AXChartDescriptor(
            title: nil,
            summary: nil,
            xAxis: xAxis,
            yAxis: yAxis,
            additionalAxes: [],
            series: [
                AXDataSeriesDescriptor(
                    name: name,
                    isContinuous: true,
                    dataPoints: zip(days, marks).map { .init(x: $0, y: $1.value) }
                ),
            ]
        )
    }
}

extension Array where Element == ValuationPoint {
    /// Complete days only: a day whose value is partial is left out.
    var chartPoints: [ChartPoint] { compactMap(\.chartPoint) }
}

extension Array where Element == ReturnPoint {
    var chartPoints: [ChartPoint] {
        compactMap { point in
            CalendarDay(point.date).map { ChartPoint(day: $0, value: point.value) }
        }
    }
}
