import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The web's Net Worth dashboard tab: net worth with its change over the
/// period, its history, and what it is made of.
struct NetWorthDashboard: View {
    @Environment(AppModel.self) private var app
    let model: NetWorthModel
    @State private var height: CGFloat = 0
    @State private var headerHeight: CGFloat = 0

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { snapshot in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    header(snapshot)
                        .padding(.horizontal, Theme.pageInset)
                        .padding(.top, 8)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { headerHeight = $0 }

                    VStack(alignment: .leading, spacing: 0) {
                        VStack(spacing: 12) {
                            ValueChart(
                                points: snapshot.history.points.chartPoints,
                                format: { app.formatter.compactAmount($0, currency: snapshot.summary.currency) },
                                color: Theme.netWorth
                            )
                            .frame(height: 240)
                            PeriodPicker(period: $model.period)
                                .padding(.horizontal, Theme.pageInset)
                        }
                        .padding(.top, 12)
                        .padding(.bottom, 40)

                        VStack(spacing: 12) {
                            section(
                                title: L10n.t("holdings:assets"),
                                total: snapshot.summary.totalAssets,
                                lines: snapshot.summary.assets,
                                currency: snapshot.summary.currency
                            )
                            if !snapshot.summary.liabilities.isEmpty {
                                section(
                                    title: L10n.t("holdings:liabilities"),
                                    total: snapshot.summary.totalLiabilities,
                                    lines: snapshot.summary.liabilities,
                                    currency: snapshot.summary.currency
                                )
                            }
                        }
                        .padding(.horizontal, Theme.pageInset)
                        .padding(.bottom, 24)
                    }
                    .dashboardWash(Theme.netWorth, minHeight: height - headerHeight)
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        .background(PageBackground())
        .refreshable { await app.refresh() }
    }

    private func header(_ snapshot: NetWorthSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Eyebrow("\(L10n.t("holdings:net_worth")) · \(Labels.period(model.period))")
            HStack(spacing: 6) {
                AmountText(value: snapshot.summary.netWorth, currency: snapshot.summary.currency)
                    .font(.system(size: 36, weight: .regular))
                    .tracking(-0.5)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                InlinePrivacyToggle()
            }
            GainText(
                amount: snapshot.history.points.count > 1 ? snapshot.history.change : nil,
                percent: snapshot.history.changePercent,
                currency: snapshot.summary.currency
            )
            .font(.subheadline)
            if snapshot.summary.valueStatus != .complete {
                Label(L10n.t("native:incomplete_accounts"), ph: "ph-warning-circle", size: 14)
                    .font(.caption)
                    .foregroundStyle(Theme.warning)
            }
        }
    }

    private func section(title: String, total: Decimal, lines: [NetWorthLine], currency: String) -> some View {
        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                Eyebrow(title)
                Spacer(minLength: 12)
                AmountText(value: total, currency: currency)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
            }
            .padding(.horizontal, Theme.pageInset)
            .padding(.vertical, 14)
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                Rectangle().fill(Theme.border).frame(height: 0.5).padding(.leading, Theme.pageInset)
                HStack {
                    Text(verbatim: Labels.netWorthCategory(line.category, fallback: line.name))
                        .foregroundStyle(Theme.foreground)
                        .lineLimit(1)
                    Spacer(minLength: 12)
                    AmountText(value: line.value, currency: currency)
                        .font(.body.weight(.medium))
                        .foregroundStyle(Theme.foreground)
                        .lineLimit(1)
                }
                .padding(.horizontal, Theme.pageInset)
                .padding(.vertical, 13)
            }
        }
        .card(padding: 0)
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

extension Array where Element == NetWorthPoint {
    var chartPoints: [ChartPoint] {
        compactMap { point in
            guard point.valueStatus == .complete, let day = CalendarDay(point.date) else { return nil }
            return ChartPoint(day: day, value: point.netWorth)
        }
    }
}
