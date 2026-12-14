import Charts
import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Spending by day, week or month with its average, or each bar beside the
/// same point of the period before.
struct SpendingChart: View {
    @Environment(AppModel.self) private var app
    let model: SpendingModel
    let periods: DashboardPeriodModel
    let compares: Bool

    var body: some View {
        let part = model.overview
        Group {
            if let overview = part.value {
                if compares, overview.priorFailed {
                    failure(nil)
                } else if !overview.bars.contains(where: { $0.amount != 0 }), !compares {
                    VStack(spacing: 10) {
                        PhIcon("ph-credit-card", size: 40)
                            .foregroundStyle(Theme.mutedForeground.opacity(0.3))
                            .accessibilityHidden(true)
                        Text(L10n.t("spending:tabContent.noSpendingInPeriod"))
                            .font(Theme.textSM)
                            .foregroundStyle(Theme.mutedForeground)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    VStack(spacing: 8) {
                        if compares { legend }
                        SpendingBars(
                            columns: columns(overview),
                            average: compares ? nil : overview.average,
                            averageName: L10n.t("spending:tabContent.\(Self.averageKey(bucket))"),
                            positionName: L10n.t("spending:tabContent.\(Self.positionKey(bucket))"),
                            compares: compares,
                            currency: overview.currency
                        )
                    }
                    .padding(.top, 8)
                    .padding(.bottom, 18)
                    .opacity(part.isStale ? 0.5 : 1)
                }
            } else if let message = part.errorMessage {
                failure(message)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var bucket: BucketSize { periods.spending.bucket }

    private func failure(_ message: String?) -> some View {
        PartError(title: L10n.t("spending:tabContent.loadError"), message: message) { app.noteLocalChange() }
            .frame(maxHeight: .infinity)
    }

    private func columns(_ overview: SpendingOverview) -> [SpendingBars.Column] {
        guard compares else {
            return overview.bars.enumerated().map { index, bar in
                .init(
                    id: index,
                    name: app.formatter.barName(bar, size: bucket, today: periods.today),
                    current: bar,
                    prior: nil,
                    difference: nil
                )
            }
        }
        return overview.comparison.enumerated().map { index, pair in
            .init(
                id: index,
                name: (index + 1).formatted(.number.locale(app.formatter.locale)),
                current: pair.current,
                prior: pair.prior,
                difference: pair.difference
            )
        }
    }

    private var legend: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 16) { legendItems }
            VStack(alignment: .leading, spacing: 4) { legendItems }
        }
        .font(Theme.text2XS)
        .foregroundStyle(Theme.mutedForeground)
    }

    @ViewBuilder private var legendItems: some View {
        let period = periods.spending
        Swatch(color: Theme.spending, text: dates(period.range))
        Swatch(color: Theme.mutedForeground.opacity(0.4), text: dates(period.prior))
        Text(L10n.t("spending:tabContent.\(Self.positionKey(bucket))"))
    }

    private func dates(_ range: DayRange) -> String {
        guard let from = CalendarDay(range.from), let to = CalendarDay(range.to) else { return "" }
        return app.formatter.dates(from: from, to: to)
    }

    private static func positionKey(_ size: BucketSize) -> String {
        switch size {
        case .day: "comparisonDays"
        case .week: "comparisonWeeks"
        case .month: "comparisonMonths"
        }
    }

    private static func averageKey(_ size: BucketSize) -> String {
        switch size {
        case .day: "dailyAvg"
        case .week: "weeklyAvg"
        case .month: "monthlyAvg"
        }
    }
}

private struct Swatch: View {
    let color: Color
    let text: String

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(color).frame(width: 8, height: 8)
            Text(verbatim: text).lineLimit(1)
        }
    }
}

private struct SpendingBars: View {
    struct Column: Identifiable, Equatable {
        let id: Int
        let name: String
        let current: SpendingBar?
        let prior: SpendingBar?
        let difference: Decimal?
    }

    @Environment(AppModel.self) private var app
    @Environment(\.layoutDirection) private var textDirection
    @State private var width: CGFloat = 0
    @State private var selected: Column?
    @State private var tooltipWidth: CGFloat = 0
    let columns: [Column]
    let average: Decimal?
    let averageName: String
    let positionName: String
    let compares: Bool
    let currency: String

    /// The room one column has.
    private var slot: CGFloat { width / CGFloat(max(columns.count, 1)) }
    private var barWidth: CGFloat { compares ? min(20, slot * 0.4) : min(28, slot * 0.8) }
    /// Half the distance between the two bars of a column, in columns.
    private var offset: Double { slot > 0 ? Double((barWidth + min(2, slot * 0.1)) / 2 / slot) : 0.2 }

    /// From zero, with room above the tallest bar.
    private var range: ClosedRange<Double> {
        let amounts = columns.flatMap { [$0.current?.amount.double, compares ? $0.prior?.amount.double : nil] }.compactMap { $0 }
        let (low, high) = (min(0, amounts.min() ?? 0), max(0, amounts.max() ?? 0))
        return high > low ? ChartSeries.stepped(low, high) : low...(low + 1)
    }

    var body: some View {
        VStack(spacing: 6) {
            chart
            names
        }
        // Time runs left to right in every language, as on the web.
        .environment(\.layoutDirection, .leftToRight)
        .sensoryFeedback(.selection, trigger: selected?.id) { _, id in id != nil }
    }

    private var chart: some View {
        Chart {
            ForEach(columns) { column in
                if let bar = column.current {
                    BarMark(
                        x: .value(positionName, Double(column.id) - (compares ? offset : 0)),
                        y: .value(currency, bar.amount.double),
                        width: .fixed(barWidth)
                    )
                    .clipShape(UnevenRoundedRectangle(topLeadingRadius: 4, topTrailingRadius: 4))
                    .foregroundStyle(
                        bar.isFuture
                            ? AnyShapeStyle(Theme.muted.opacity(0.7))
                            : AnyShapeStyle(LinearGradient(colors: Theme.spendingBar, startPoint: .top, endPoint: .bottom))
                    )
                    .accessibilityLabel(name(bar))
                    .accessibilityValue(app.formatter.amount(bar.amount, currency: currency))
                }
                if compares, let bar = column.prior {
                    BarMark(
                        x: .value(positionName, Double(column.id) + offset),
                        y: .value(currency, bar.amount.double),
                        width: .fixed(barWidth)
                    )
                    .clipShape(UnevenRoundedRectangle(topLeadingRadius: 4, topTrailingRadius: 4))
                    .foregroundStyle(Theme.mutedForeground.opacity(0.4))
                    .accessibilityLabel(name(bar))
                    .accessibilityValue(app.formatter.amount(bar.amount, currency: currency))
                }
            }
            if let average {
                RuleMark(y: .value(averageName, average.double))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    .foregroundStyle(Theme.mutedForeground.opacity(0.4))
                    .accessibilityLabel(averageName)
                    .accessibilityValue(app.formatter.amount(average, currency: currency))
            }
        }
        .chartXScale(domain: -0.5...(Double(max(columns.count, 1)) - 0.5))
        .chartYAxis(.hidden)
        .chartXAxis(.hidden)
        .chartYScale(domain: range)
        .chartOverlay { proxy in reader(proxy) }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }

    /// Each name centred under its column.
    private var names: some View {
        ZStack {
            ForEach(shownNames, id: \.self) { index in
                Text(verbatim: columns[index].name)
                    .font(Theme.text2XS)
                    .foregroundStyle(Theme.mutedForeground)
                    .fixedSize()
                    .position(x: slot * (CGFloat(index) + 0.5), y: 7)
            }
        }
        .frame(height: 14)
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
        .accessibilityHidden(true)
    }

    /// The columns whose names fit beside each other.
    private var shownNames: [Int] {
        let longest = columns.map(\.name.count).max() ?? 0
        let room = CGFloat(longest) * 6.5 + (longest <= 2 ? 8 : 14)
        let step = max(1, Int((room / max(slot, 1)).rounded(.up)))
        return Array(stride(from: 0, to: columns.count, by: step))
    }

    private func name(_ bar: SpendingBar) -> String {
        guard let from = CalendarDay(bar.from), let to = CalendarDay(bar.to) else { return "" }
        return from == to ? app.formatter.date(from) : app.formatter.dates(from: from, to: to)
    }

    private func reader(_ proxy: ChartProxy) -> some View {
        GeometryReader { geometry in
            let plot = proxy.plotFrame.map { geometry[$0] } ?? .zero
            ZStack(alignment: .topLeading) {
                Rectangle()
                    .fill(.clear)
                    .contentShape(Rectangle())
                    .chartReading { location in
                        let index = location
                            .flatMap { proxy.value(atX: $0.x - plot.minX, as: Double.self) }
                            .map { Int($0.rounded()) }
                        let column = index.flatMap { columns.indices.contains($0) ? columns[$0] : nil }
                        if column != selected { selected = column }
                    }
                if let selected, let x = proxy.position(forX: Double(selected.id)) {
                    Rectangle()
                        .fill(Theme.mutedForeground.opacity(0.08))
                        .frame(width: slot, height: plot.height)
                        .offset(x: plot.minX + x - slot / 2, y: plot.minY)
                        .allowsHitTesting(false)
                    tooltip(selected)
                        .environment(\.layoutDirection, textDirection)
                        .fixedSize()
                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { tooltipWidth = $0 }
                        .offset(
                            x: min(max(0, plot.minX + x - tooltipWidth / 2), max(0, geometry.size.width - tooltipWidth)),
                            y: 0
                        )
                        .opacity(tooltipWidth == 0 ? 0 : 1)
                        .allowsHitTesting(false)
                }
            }
        }
    }

    private func tooltip(_ column: Column) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if compares {
                Text(verbatim: "\(positionName) · \(column.name)").foregroundStyle(Theme.mutedForeground)
                row(column.current, Theme.spending)
                row(column.prior, Theme.mutedForeground.opacity(0.4))
                if let difference = column.difference {
                    Hairline()
                    HStack {
                        Text(L10n.t("spending:tabContent.comparisonDifference"))
                            .foregroundStyle(Theme.mutedForeground)
                        Spacer(minLength: 16)
                        figure(difference)
                    }
                }
            } else if let bar = column.current {
                Text(verbatim: name(bar)).foregroundStyle(Theme.mutedForeground)
                figure(bar.isFuture ? nil : bar.amount).fontWeight(.semibold)
                if let average {
                    Text(verbatim: "\(averageName) · \(app.formatter.compactAmount(average, currency: currency))")
                        .foregroundStyle(Theme.mutedForeground.opacity(0.8))
                }
            }
        }
        .font(Theme.textXS)
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
        .monospacedDigit()
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .tooltipSurface()
    }

    @ViewBuilder private func row(_ bar: SpendingBar?, _ color: Color) -> some View {
        HStack {
            Swatch(color: color, text: bar.map(name) ?? "—")
            Spacer(minLength: 16)
            figure(bar.flatMap { $0.isFuture ? nil : $0.amount })
        }
    }

    private func figure(_ value: Decimal?) -> some View {
        Text(verbatim: value.map { app.formatter.amount($0, currency: currency) } ?? "—")
            .fontWeight(.medium)
            .foregroundStyle(Theme.foreground)
    }
}
