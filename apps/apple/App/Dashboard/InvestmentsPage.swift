import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Total value, the period's gain and return, the value chart, then accounts,
/// the largest holdings and goals (`pages/dashboard/dashboard-content.tsx`).
struct InvestmentsPage: View {
    let model: InvestmentsModel
    let periods: DashboardPeriodModel

    var body: some View {
        DashboardScroll { _ in
            InvestmentsHeader(model: model, periods: periods)
        } content: { layout in
            DashboardBody(color: color, layout: layout) {
                InvestmentsChart(model: model, color: color)
            } periods: {
                PortfolioPeriodBar(periods: periods, period: periods.investments, isWide: layout.isWide)
            } content: {
                DashboardColumns(layout: layout) {
                    DashboardAccounts(model: model, period: periods.investments)
                } trailing: {
                    TopHoldingsCard(model: model)
                    GoalsCard(goals: model.goals)
                }
            }
        }
    }

    private var color: Color {
        (model.valuation.value?.valuation.totalValue ?? 0) < 0 ? Theme.loss : Theme.investments
    }
}

private struct InvestmentsHeader: View {
    @Environment(AppModel.self) private var app
    let model: InvestmentsModel
    let periods: DashboardPeriodModel

    var body: some View {
        let period = periods.investments
        let valuation = model.valuation.value?.valuation
        let name = app.formatter.periodName(period.label)
        VStack(alignment: .leading, spacing: 2) {
            if let portfolio = model.portfolio {
                Text(verbatim: portfolio.name)
                    .font(.caption)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(1)
            }
            DashboardHeader(
                caption: "\(L10n.t("dashboard:tabs.investments")) · \(name)",
                note: period.isHistorical ? L10n.t("common:currentValue") : nil,
                earlier: period.earlier,
                later: period.later,
                step: { periods.select($0, on: period) }
            ) {
                if let valuation, valuation.valueStatus == .complete, model.valuation.errorMessage == nil {
                    HeroAmount(value: valuation.totalValue, currency: valuation.baseCurrency)
                } else if model.valuation.isWaiting {
                    FigurePlaceholder(width: 190, height: 34)
                } else {
                    Text(L10n.t("performance:not_available"))
                        .font(.title.weight(.regular))
                        .foregroundStyle(Theme.mutedForeground)
                }
            } detail: {
                detail(period, name: name)
            }
            if let message = model.valuation.errorMessage {
                warning(message)
            } else if let valuation, valuation.valueStatus != .complete {
                ForEach(valuation.notices.isEmpty ? [L10n.t("native:incomplete_accounts")] : valuation.notices, id: \.self) {
                    warning($0)
                }
            }
            if app.isUpdating {
                Label(L10n.t("native:syncing"), ph: "ph-arrows-clockwise", size: 14)
                    .font(.caption)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    private func warning(_ text: String) -> some View {
        Label(text, ph: "ph-warning-circle", size: 14)
            .font(.caption)
            .foregroundStyle(Theme.warning)
    }

    @ViewBuilder private func detail(_ period: PortfolioPeriod, name: String) -> some View {
        if model.performance.isWaiting {
            FigurePlaceholder(width: 170)
        } else {
            let gain = model.shownGain(period: period, today: periods.today)
            HStack(spacing: 10) {
                if let gain {
                    GainText(amount: gain, percent: nil, currency: app.baseCurrency, showsCurrency: false)
                } else {
                    Text(L10n.t("performance:not_available"))
                        .foregroundStyle(Theme.mutedForeground)
                }
                Rectangle().fill(Theme.secondary).frame(width: 1, height: 14)
                ReturnButton(
                    report: model.performance.value,
                    presented: model.history.value?.hasGaps == true ? nil : model.performance.value?.presentedReturn,
                    accounts: model.valuation.value?.accounts ?? []
                )
                if period.isHistorical {
                    Text(L10n.t("common:periodReturn", name))
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                }
            }
            .opacity(model.performance.isStale ? 0.5 : 1)
        }
    }
}

private struct InvestmentsChart: View {
    @Environment(AppModel.self) private var app
    let model: InvestmentsModel
    let color: Color

    var body: some View {
        DashboardChart(part: model.history, title: L10n.t("common:component.total_value"), color: color) {
            app.formatter.amount($0, currency: app.baseCurrency)
        }
    }
}

/// A dashboard's history with its waiting, empty and failed states in the
/// chart's own room.
struct DashboardChart: View {
    @Environment(AppModel.self) private var app
    let part: LoadablePart<ChartSeries>
    let title: String
    let color: Color
    let format: (Decimal) -> String

    var body: some View {
        DashboardChartView(
            series: part.value,
            isStale: part.isStale,
            errorMessage: part.errorMessage,
            title: title,
            color: color,
            format: format
        )
    }
}

struct DashboardChartView: View {
    @Environment(AppModel.self) private var app
    let series: ChartSeries?
    let isStale: Bool
    let errorMessage: String?
    let title: String
    let color: Color
    let format: (Decimal) -> String

    var body: some View {
        if let series, !series.points.isEmpty {
            ValueChart(series: series, title: title, color: color, format: format)
                .opacity(isStale ? 0.5 : 1)
                .animation(.easeOut(duration: 0.15), value: isStale)
        } else if let errorMessage {
            PartError(title: L10n.t("native:error_title"), message: errorMessage) { app.noteLocalChange() }
                .padding(.horizontal, Theme.pageInset)
                .frame(maxHeight: .infinity)
        } else if series != nil {
            Text(L10n.t("insights:networth.no_history_data"))
                .font(.subheadline)
                .foregroundStyle(Theme.mutedForeground)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
