import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Key figures of a holding (as the core computed them) and its price history.
struct HoldingDetailView: View {
    @Environment(AppModel.self) private var app
    @State private var model: HoldingDetailModel

    /// `scope` is where the holding was opened from: the same asset is a
    /// different position in all accounts and in one portfolio.
    init(holding: HoldingRecord, scope: PortfolioScope) {
        _model = State(initialValue: HoldingDetailModel(holding: holding, scope: scope))
    }

    private var holding: HoldingRecord { model.holding }

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 12) {
                        HoldingAvatar(holding: holding)
                        if let name = holding.name {
                            Text(verbatim: name)
                                .font(Theme.textSM)
                                .foregroundStyle(Theme.mutedForeground)
                                .lineLimit(2)
                        }
                    }
                    .padding(.bottom, 6)
                    AmountText(value: holding.marketValue.base, currency: holding.baseCurrency)
                        .font(.system(size: 34, weight: .regular))
                        .tracking(-0.5)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                    GainText(
                        amount: holding.totalGain?.base,
                        percent: holding.baseRatios.totalGain,
                        currency: holding.baseCurrency
                    )
                    .font(Theme.textSM)
                    if model.isGone {
                        Text(L10n.t("native:holding_gone"))
                            .font(Theme.textXS)
                            .foregroundStyle(Theme.mutedForeground)
                    }
                }
                .card()

                if holding.holdingType != .cash {
                    VStack(alignment: .leading, spacing: 8) {
                        Eyebrow(L10n.t("native:price_history"))
                            .padding(.horizontal, Theme.pageInset)
                        switch model.prices {
                        case .loaded(let prices) where !prices.isEmpty:
                            ValueChart(
                                points: prices.compactMap { price in
                                    CalendarDay(price.date).map { ChartPoint(day: $0, value: price.close) }
                                },
                                format: { value in
                                    value.formatted(.currency(code: prices.last?.currency ?? holding.localCurrency))
                                }
                            )
                            .frame(height: 220)
                        case .failed(let message):
                            Text(message).foregroundStyle(Theme.mutedForeground).padding(.horizontal, Theme.pageInset)
                        case .loaded:
                            Text(L10n.t("native:no_data")).foregroundStyle(Theme.mutedForeground).padding(.horizontal, Theme.pageInset)
                        case .idle, .loading:
                            ProgressView().frame(maxWidth: .infinity, minHeight: 220)
                        }
                    }
                    .padding(.top, 16)
                    .padding(.bottom, 8)
                    .card(padding: 0)
                }

                VStack(spacing: 0) {
                    figure("native:quantity", Text(app.formatter.quantity(holding.quantity)))
                    if let price = holding.price {
                        figure("native:unit_price", AmountText(value: price, currency: holding.localCurrency))
                    }
                    figure("native:market_value", AmountText(value: holding.marketValue.local, currency: holding.localCurrency))
                    if let cost = holding.costBasis {
                        figure("native:cost_basis", AmountText(value: cost.base, currency: holding.baseCurrency))
                    }
                    if let gain = holding.unrealizedGain {
                        figure("native:unrealized_gain", GainText(amount: gain.base, percent: holding.baseRatios.unrealized, currency: holding.baseCurrency))
                    }
                    if let totalReturn = holding.totalReturn {
                        figure("native:total_return", GainText(amount: totalReturn.base, percent: holding.baseRatios.totalReturn, currency: holding.baseCurrency))
                    }
                    if let dayChange = holding.dayChange {
                        figure("native:day_change", GainText(amount: dayChange.base, percent: holding.dayChangePct, currency: holding.baseCurrency))
                    }
                    if let weight = holding.weight {
                        figure("native:weight", Text(app.formatter.percent(weight, signed: false)), isLast: true)
                    }
                }
                .card(padding: 0)
            }
            .padding(.horizontal, Theme.pageInset)
            .padding(.bottom, 24)
        }
        .background(PageBackground())
        .navigationTitle(Text(verbatim: holding.symbol ?? holding.localCurrency))
        .task(id: app.dataVersion) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private func figure(_ key: String, _ value: some View, isLast: Bool = false) -> some View {
        VStack(spacing: 0) {
            HStack {
                Text(L10n.t(key)).foregroundStyle(Theme.mutedForeground)
                Spacer(minLength: 12)
                value
                    .font(Theme.textBase.weight(.medium))
                    .monospacedDigit()
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
            }
            .padding(.horizontal, Theme.pageInset)
            .padding(.vertical, 13)
            if !isLast {
                Rectangle().fill(Theme.border).frame(height: 0.5).padding(.leading, Theme.pageInset)
            }
        }
    }
}
