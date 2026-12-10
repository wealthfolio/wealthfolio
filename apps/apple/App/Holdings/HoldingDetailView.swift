import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Key figures of a holding (as the core computed them) and its price history.
struct HoldingDetailView: View {
    @Environment(AppModel.self) private var app
    @State private var model: HoldingDetailModel

    init(holding: HoldingRecord) {
        _model = State(initialValue: HoldingDetailModel(holding: holding))
    }

    private var holding: HoldingRecord { model.holding }

    var body: some View {
        List {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    if let name = holding.name {
                        Text(verbatim: name).font(.subheadline).foregroundStyle(.secondary)
                    }
                    AmountText(value: holding.marketValue.base, currency: holding.baseCurrency)
                        .font(.largeTitle.bold())
                    GainText(
                        amount: holding.totalGain?.base,
                        percent: holding.totalGainPct,
                        currency: holding.baseCurrency
                    )
                }
            }

            if holding.holdingType != .cash {
                Section(L10n.t("native:price_history")) {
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
                    case .failed(let message):
                        Text(message).foregroundStyle(.secondary)
                    case .loaded:
                        Text(L10n.t("native:no_data")).foregroundStyle(.secondary)
                    case .idle, .loading:
                        ProgressView()
                    }
                }
            }

            Section {
                figure("native:quantity", Text(app.formatter.quantity(holding.quantity)))
                if let price = holding.price {
                    figure("native:unit_price", AmountText(value: price, currency: holding.localCurrency))
                }
                figure("native:market_value", AmountText(value: holding.marketValue.local, currency: holding.localCurrency))
                if let cost = holding.costBasis {
                    figure("native:cost_basis", AmountText(value: cost.base, currency: holding.baseCurrency))
                }
                if let gain = holding.unrealizedGain {
                    figure("native:unrealized_gain", GainText(amount: gain.base, percent: holding.unrealizedGainPct, currency: holding.baseCurrency))
                }
                if let totalReturn = holding.totalReturn {
                    figure("native:total_return", GainText(amount: totalReturn.base, percent: holding.totalReturnPct, currency: holding.baseCurrency))
                }
                if let dayChange = holding.dayChange {
                    figure("native:day_change", GainText(amount: dayChange.base, percent: holding.dayChangePct, currency: holding.baseCurrency))
                }
                if let weight = holding.weight {
                    figure("native:weight", Text(app.formatter.percent(weight, signed: false)))
                }
            }
        }
        .navigationTitle(Text(verbatim: holding.symbol ?? holding.localCurrency))
        .task(id: app.dataVersion) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private func figure(_ key: String, _ value: some View) -> some View {
        LabeledContent(L10n.t(key)) { value }
    }
}
