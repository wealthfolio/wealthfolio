import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// What was spent in the period and how it compares, the bars, then where it
/// went, the month's budget, the latest transactions and what stands out
/// (`features/spending/components/spending-tab-content.tsx`).
struct SpendingPage: View {
    let model: SpendingModel
    let periods: DashboardPeriodModel
    /// Draws the period before beside this one.
    let compares: Bool

    var body: some View {
        DashboardScroll { layout in
            SpendingHeader(model: model, periods: periods, isWide: layout.isRoomy)
        } content: { layout in
            DashboardBody(color: Theme.spending, layout: layout, gap: 20) {
                SpendingChart(model: model, periods: periods, compares: compares)
                    .padding(.horizontal, layout.isRoomy ? 24 : Theme.pageInset)
            } periods: {
                SpendingPeriodBar(periods: periods, isWide: layout.isRoomy)
            } content: {
                let period = periods.spending
                if layout.isWide {
                    DashboardColumns(layout: layout) {
                        SpendingDistribution(part: model.overview)
                        RecentSpendingCard(part: model.recent, today: periods.today)
                        SpendingStages(isWide: true)
                    } trailing: {
                        SpendingBudgetCard(model: model, period: period)
                        SpendingSignals(overview: model.overview.value)
                        SpendingEventCard(part: model.event)
                    }
                } else {
                    VStack(spacing: 28) {
                        SpendingDistribution(part: model.overview)
                        SpendingBudgetCard(model: model, period: period)
                        RecentSpendingCard(part: model.recent, today: periods.today)
                        SpendingSignals(overview: model.overview.value)
                        SpendingEventCard(part: model.event)
                        SpendingStages(isWide: layout.isRoomy)
                    }
                }
            }
        }
    }
}

private struct SpendingHeader: View {
    @Environment(AppModel.self) private var app
    let model: SpendingModel
    let periods: DashboardPeriodModel
    let isWide: Bool

    var body: some View {
        let layout = isWide
            ? AnyLayout(HStackLayout(alignment: .bottom, spacing: 24))
            : AnyLayout(VStackLayout(alignment: .leading, spacing: 18))
        layout {
            headline
            if isWide { Spacer(minLength: 0) }
            if let overview = model.overview.value {
                CashFlowStrip(flow: overview.cashFlow, currency: overview.currency)
                    .opacity(model.overview.isStale ? 0.5 : 1)
            } else if model.overview.isWaiting {
                FigurePlaceholder(width: 220, height: 32)
            }
        }
    }

    private var headline: some View {
        let period = periods.spending
        let overview = model.overview.value
        return DashboardHeader(
            caption: "\(L10n.t("spending:tabContent.spentLabel")) · \(app.formatter.periodName(period.label))",
            earlier: period.earlier,
            later: period.later,
            step: { periods.select(onSpending: $0) }
        ) {
            if let overview {
                HeroAmount(value: overview.total, currency: overview.currency)
                    .opacity(model.overview.isStale ? 0.5 : 1)
            } else if model.overview.isWaiting {
                FigurePlaceholder(width: 190, height: 34)
            } else {
                Text(L10n.t("performance:not_available"))
                    .font(Theme.textDisplay.weight(.regular))
                    .foregroundStyle(Theme.mutedForeground)
            }
        } detail: {
            if let overview {
                VStack(alignment: .leading, spacing: 2) {
                    if let change = overview.change { delta(change) }
                    if overview.excludedCategoryCount > 0 {
                        Text(L10n.plural(
                            "spending:tabContent.excludedCategoriesHint",
                            count: Int(overview.excludedCategoryCount)
                        ))
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                    }
                }
                .opacity(model.overview.isStale ? 0.5 : 1)
            } else if model.overview.isWaiting {
                FigurePlaceholder(width: 170)
            }
        }
    }

    /// Spending less is the good direction, and neither is a gain or a loss.
    @ViewBuilder private func delta(_ change: SpendingChange) -> some View {
        if change.isAboutTheSame {
            Text(L10n.t("spending:tabContent.aboutSame")).foregroundStyle(Theme.mutedForeground)
        } else {
            WrappingRow(spacing: 10) {
                Group {
                    Text(verbatim: app.formatter.signedNumber(change.amount))
                    if let ratio = change.ratio {
                        Rectangle().fill(Theme.secondary).frame(width: 1, height: 14).padding(.leading, 8)
                        Text(verbatim: app.formatter.percent(ratio))
                    }
                }
                .monospacedDigit()
                .foregroundStyle(change.amount > 0 ? Theme.destructive : Theme.success)
                Text(L10n.t("spending:tabContent.fromPriorPeriod"))
                    .foregroundStyle(Theme.mutedForeground)
            }
            .accessibilityElement(children: .combine)
        }
    }
}

/// Income, spending, savings when there were any, and what is left
/// (`cash-flow-strip.tsx`).
private struct CashFlowStrip: View {
    @Environment(AppModel.self) private var app
    let flow: CashFlow
    let currency: String

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .bottom, spacing: 24) { figures }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 120), alignment: .leading)], alignment: .leading) { figures }
        }
    }

    @ViewBuilder private var figures: some View {
        figure("income", flow.income, signed: true, Theme.success)
        figure("spending", flow.spending, signed: false, Theme.foreground)
        if let saved = flow.netSaved {
            figure("netSaved", saved, signed: false, Theme.saving)
        }
        figure("net", flow.net, signed: true, flow.net >= 0 ? Theme.success : Theme.destructive)
    }

    private func figure(_ key: String, _ value: Decimal, signed: Bool, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(L10n.t("spending:cashFlow.\(key)"))
                .font(Theme.text2XS.weight(.light))
                .tracking(0.3)
                .foregroundStyle(Theme.mutedForeground)
            Text(verbatim: app.formatter.compactAmount(value, currency: currency, signed: signed, signsZero: true))
                .font(Theme.textSM.weight(.medium))
                .monospacedDigit()
                .foregroundStyle(color)
        }
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .combine)
    }
}
