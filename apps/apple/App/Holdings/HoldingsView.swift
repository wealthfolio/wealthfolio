import SwiftUI
import WealthfolioBridge
import WealthfolioKit

struct HoldingsView: View {
    @Environment(AppModel.self) private var app
    @State private var model = HoldingsModel()

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { list in
            List {
                if let valuation = model.valuation {
                    Section {
                        LabeledContent(L10n.t("dashboard:total_value")) {
                            AmountText(value: valuation.totalValue, currency: valuation.baseCurrency)
                                .font(.headline)
                        }
                    }
                }
                if !list.incompleteAccountIds.isEmpty {
                    Label(L10n.t("native:incomplete_accounts"), systemImage: "hourglass")
                        .foregroundStyle(.orange)
                }
                Section {
                    Picker(L10n.t("native:tab.holdings"), selection: $model.filter) {
                        Text(L10n.t("native:all")).tag(HoldingsModel.Filter.all)
                        Text(L10n.t("native:securities")).tag(HoldingsModel.Filter.securities)
                        Text(L10n.t("native:cash")).tag(HoldingsModel.Filter.cash)
                    }
                    .pickerStyle(.segmented)
                    .listRowSeparator(.hidden)
                }
                if model.visibleHoldings.isEmpty {
                    ContentUnavailableView(L10n.t("native:no_holdings_title"), systemImage: "tray")
                } else {
                    ForEach(model.visibleHoldings, id: \.id) { holding in
                        NavigationLink {
                            HoldingDetailView(holding: holding)
                        } label: {
                            HoldingRow(holding: holding)
                        }
                    }
                }
            }
            .searchable(text: $model.searchText, prompt: L10n.t("common:search"))
        }
        .navigationTitle(L10n.t("native:tab.holdings"))
        .toolbar { ToolbarItem(placement: .primaryAction) { PrivacyToggle() } }
        .refreshable { await app.refresh() }
        .task(id: app.dataVersion) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

private struct HoldingRow: View {
    @Environment(AppModel.self) private var app
    let holding: HoldingRecord

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: holding.symbol ?? holding.localCurrency).font(.headline)
                if let name = holding.name {
                    Text(verbatim: name).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                AmountText(value: holding.marketValue.base, currency: holding.baseCurrency)
                HStack(spacing: 6) {
                    GainText(amount: nil, percent: holding.totalGainPct, currency: holding.baseCurrency)
                    if let weight = holding.weight {
                        Text(app.formatter.percent(weight, signed: false))
                            .foregroundStyle(.secondary)
                    }
                }
                .font(.caption)
            }
        }
    }
}
