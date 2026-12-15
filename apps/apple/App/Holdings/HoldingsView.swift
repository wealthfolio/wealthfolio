import SwiftUI
import WealthfolioBridge
import WealthfolioKit

struct HoldingsView: View {
    @Environment(AppModel.self) private var app
    @State private var model = HoldingsModel()

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { list in
            ScrollView {
                LazyVStack(spacing: 8) {
                    if let valuation = model.valuation {
                        VStack(alignment: .leading, spacing: 6) {
                            Eyebrow(L10n.t("dashboard:total_value"))
                            AmountText(value: valuation.totalValue, currency: valuation.baseCurrency)
                                .font(.system(size: 28, weight: .bold))
                                .tracking(-0.5)
                                .lineLimit(1)
                                .minimumScaleFactor(0.6)
                        }
                        .card()
                    }
                    ChipPicker(
                        options: [
                            (value: HoldingsModel.Filter.all, label: L10n.t("native:all")),
                            (value: HoldingsModel.Filter.securities, label: L10n.t("native:securities")),
                            (value: HoldingsModel.Filter.cash, label: L10n.t("native:cash")),
                        ],
                        selection: $model.filter
                    )
                    .padding(.vertical, 8)
                    if !list.incompleteAccountIds.isEmpty {
                        Label(L10n.t("native:incomplete_accounts"), ph: "ph-hourglass", size: 15)
                            .font(Theme.textNote)
                            .foregroundStyle(Theme.warning)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if model.visibleHoldings.isEmpty {
                        ContentUnavailableView {
                            EmptyStateLabel(L10n.t("native:no_holdings_title"), icon: "ph-tray")
                        }
                            .card()
                    } else {
                        ForEach(model.visibleHoldings, id: \.id) { holding in
                            NavigationLink {
                                HoldingDetailView(holding: holding, scope: .all)
                            } label: {
                                HoldingRow(holding: holding)
                                    .card(padding: 14)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(.horizontal, Theme.pageInset)
                .padding(.bottom, 24)
            }
            .searchable(text: $model.searchText, prompt: L10n.t("common:search"))
        }
        .background(PageBackground())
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
        HStack(alignment: .center, spacing: 12) {
            HoldingAvatar(holding: holding)
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: holding.symbol ?? holding.localCurrency)
                    .font(Theme.textBase.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                    .lineLimit(1)
                Text(verbatim: holding.name ?? holding.localCurrency)
                    .font(Theme.textSM)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 3) {
                AmountText(value: holding.marketValue.base, currency: holding.baseCurrency)
                    .font(Theme.textBase.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                if holding.holdingType == .cash {
                    if let weight = holding.weight {
                        Text("\(L10n.t("native:weight")) \(app.formatter.percent(weight, signed: false))")
                            .font(Theme.textNote)
                            .monospacedDigit()
                            .foregroundStyle(Theme.mutedForeground)
                    }
                } else {
                    GainText(amount: holding.totalGain?.base, percent: holding.baseRatios.totalGain, currency: holding.baseCurrency)
                        .font(Theme.textNote)
                }
            }
            .layoutPriority(1)
        }
    }
}

/// A round mark for a holding: the currency sign on charcoal for cash, the
/// symbol's first letter on grey for a security.
struct HoldingAvatar: View {
    let holding: HoldingRecord

    var body: some View {
        if holding.holdingType == .cash {
            letter
        } else {
            TickerAvatar(
                symbol: holding.symbol,
                exchangeMic: holding.exchangeMic,
                instrumentType: holding.instrumentType
            ) { letter }
        }
    }

    private var letter: some View {
        let isCash = holding.holdingType == .cash
        return Text(verbatim: isCash ? currencySymbol : initial)
            .font(.system(size: isCash ? 15 : 16, weight: .semibold))
            .lineLimit(1)
            .minimumScaleFactor(0.6)
            .foregroundStyle(isCash ? Color.white : Theme.foreground)
            .frame(width: 40, height: 40)
            .background(isCash ? Color(light: 0x4A4A4A, dark: 0x3A3A3E) : Theme.secondary, in: Circle())
            .accessibilityHidden(true)
    }

    private var initial: String {
        String((holding.symbol ?? holding.localCurrency).prefix(1)).uppercased()
    }

    private var currencySymbol: String {
        let symbol = Locale.current.currencySymbol(for: holding.localCurrency)
        return symbol.count <= 3 ? symbol : String(holding.localCurrency.prefix(1))
    }
}

private extension Locale {
    func currencySymbol(for code: String) -> String {
        var components = Locale.Components(locale: self)
        components.currency = Locale.Currency(code)
        return Locale(components: components).currencySymbol ?? code
    }
}
