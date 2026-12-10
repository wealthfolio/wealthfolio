import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The web dashboard's holdings card (`top-holdings.tsx`): the largest
/// securities, each with its value and gain, then the rest as stacked
/// avatars. The filter menu picks the gain shown, the order and the name.
struct TopHoldingsCard: View {
    @Environment(AppModel.self) private var app
    @State private var model = HoldingsModel()
    @AppStorage("dashboard-holdings-widget-performance-mode") private var mode: PerformanceMode = .pnl
    @AppStorage("holdings-widget-sort-by") private var sortBy: SortBy = .value
    @AppStorage("holdings-widget-display-mode") private var display: Display = .symbol

    private static let maxShown = 7
    private static let maxAvatars = 5

    enum PerformanceMode: String, CaseIterable {
        case daily, unrealized, pnl, `return`
    }

    enum SortBy: String, CaseIterable {
        case value, gain
    }

    enum Display: String, CaseIterable {
        case symbol, name
    }

    /// Securities only: cash and alternative assets are left out, as on the web.
    private var holdings: [HoldingRecord] {
        let securities = (model.state.value?.holdings ?? []).filter { $0.holdingType == .security }
        switch sortBy {
        case .value:
            return securities.sorted { ($0.marketValue.base ?? 0) > ($1.marketValue.base ?? 0) }
        case .gain:
            return securities.sorted { (gain(of: $0).amount ?? 0) > (gain(of: $1).amount ?? 0) }
        }
    }

    var body: some View {
        VStack(spacing: 10) {
            header
            content
        }
        .task(id: app.dataVersion) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private var header: some View {
        HStack(spacing: 4) {
            Text(L10n.t("dashboard:holdings.title"))
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(Theme.foreground)
            Spacer()
            filterMenu
            NavigationLink {
                HoldingsView()
            } label: {
                HStack(spacing: 6) {
                    Text(L10n.t("dashboard:view_all"))
                    PhIcon("ph-caret-right", size: 10)
                }
                .font(.footnote)
                .foregroundStyle(Theme.mutedForeground)
                .padding(.horizontal, 8)
                .frame(height: 28)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }

    private var filterMenu: some View {
        Menu {
            Picker(L10n.t("dashboard:holdings.filter_show"), selection: $mode) {
                Text(L10n.t("dashboard:holdings.perf_daily_change")).tag(PerformanceMode.daily)
                Text(L10n.t("holdings:unrealized_pnl")).tag(PerformanceMode.unrealized)
                Text(L10n.t("dashboard:holdings.perf_total_pnl")).tag(PerformanceMode.pnl)
                Text(L10n.t("dashboard:holdings.perf_total_return")).tag(PerformanceMode.return)
            }
            .pickerStyle(.inline)
            Picker(L10n.t("dashboard:holdings.filter_sort_by"), selection: $sortBy) {
                Text(L10n.t("dashboard:holdings.sort_total_value")).tag(SortBy.value)
                Text(L10n.t("dashboard:holdings.sort_gain")).tag(SortBy.gain)
            }
            .pickerStyle(.inline)
            Picker(L10n.t("dashboard:holdings.filter_display"), selection: $display) {
                Text(L10n.t("dashboard:holdings.display_symbol")).tag(Display.symbol)
                Text(L10n.t("dashboard:holdings.display_name")).tag(Display.name)
            }
            .pickerStyle(.inline)
        } label: {
            PhIcon("ph-funnel", size: 16)
                .foregroundStyle(Theme.mutedForeground)
                .frame(width: 32, height: 28)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel(L10n.t("common:filter"))
    }

    @ViewBuilder private var content: some View {
        let all = holdings
        // Eight fit as well as seven and a "+1 more" row.
        let shown = all.count == Self.maxShown + 1 ? all : Array(all.prefix(Self.maxShown))
        let rest = Array(all.dropFirst(shown.count))
        if model.state.value == nil {
            ProgressView()
                .frame(maxWidth: .infinity, minHeight: 120)
                .card()
        } else if all.isEmpty {
            Text(L10n.t("dashboard:holdings.no_holdings"))
                .font(.subheadline)
                .foregroundStyle(Theme.mutedForeground)
                .frame(maxWidth: .infinity, minHeight: 80)
                .card()
        } else {
            VStack(spacing: 0) {
                ForEach(shown, id: \.id) { holding in
                    NavigationLink {
                        HoldingDetailView(holding: holding)
                    } label: {
                        row(holding)
                    }
                    .buttonStyle(.plain)
                    if holding.id != shown.last?.id || !rest.isEmpty {
                        Divider().overlay(Theme.border)
                    }
                }
                if !rest.isEmpty {
                    NavigationLink {
                        HoldingsView()
                    } label: {
                        moreRow(rest)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 4)
            .card(padding: 0)
        }
    }

    private func row(_ holding: HoldingRecord) -> some View {
        let symbol = Self.symbolLabel(holding)
        let title = display == .name ? (holding.name?.trimmingCharacters(in: .whitespaces)).flatMap { $0.isEmpty ? nil : $0 } ?? symbol : symbol
        let gain = gain(of: holding)
        return HStack(spacing: 12) {
            HoldingAvatar(holding: holding)
                .scaleEffect(0.8)
                .frame(width: 32, height: 32)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                    .lineLimit(1)
                Text(verbatim: shares(holding.quantity))
                    .font(.subheadline)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 4) {
                AmountText(value: holding.marketValue.base, currency: holding.baseCurrency)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                HStack(spacing: 8) {
                    GainText(amount: gain.amount, percent: nil, currency: holding.baseCurrency, showsCurrency: false)
                    PercentBadge(value: gain.percent)
                }
                .font(.subheadline)
            }
            .layoutPriority(1)
        }
        .padding(.vertical, 14)
        .contentShape(Rectangle())
    }

    private func moreRow(_ rest: [HoldingRecord]) -> some View {
        let avatars = rest.prefix(Self.maxAvatars)
        let key = rest.count > avatars.count ? "dashboard:holdings.more_holdings" : "dashboard:holdings.more"
        return HStack(spacing: 10) {
            HStack(spacing: -8) {
                ForEach(Array(avatars.enumerated()), id: \.element.id) { index, holding in
                    HoldingAvatar(holding: holding)
                        .scaleEffect(0.8)
                        .frame(width: 32, height: 32)
                        .overlay(Circle().strokeBorder(Theme.card, lineWidth: 2))
                        .zIndex(Double(avatars.count - index))
                }
            }
            Text(verbatim: L10n.plural(key, count: rest.count))
                .font(.caption)
                .foregroundStyle(Theme.mutedForeground)
            Spacer()
            PhIcon("ph-caret-right", size: 10)
                .foregroundStyle(Theme.mutedForeground)
        }
        .padding(.vertical, 14)
        .contentShape(Rectangle())
    }

    /// The gain the filter shows, in the base currency.
    private func gain(of holding: HoldingRecord) -> (amount: Decimal?, percent: Decimal?) {
        switch mode {
        case .daily: (holding.dayChange?.base, holding.dayChangePct)
        case .unrealized: (holding.unrealizedGain?.base, holding.unrealizedGainPct)
        case .pnl: (holding.totalGain?.base, holding.totalGainPct)
        case .return: (holding.totalReturn?.base, holding.totalReturnPct)
        }
    }

    private func shares(_ quantity: Decimal) -> String {
        if app.hidesAmounts { return L10n.t("native:holding_shares", ValueFormatter.maskedAmount) }
        let text = quantity.formatted(.number.precision(.fractionLength(0...3)))
        return L10n.t(quantity == 1 ? "native:holding_share" : "native:holding_shares", text)
    }

    /// The ticker without its exchange suffix, as the web shows it.
    static func symbolLabel(_ holding: HoldingRecord) -> String {
        guard let symbol = holding.symbol, !symbol.isEmpty else { return holding.name ?? holding.localCurrency }
        return symbol.split(separator: ".").first.map(String.init) ?? symbol
    }
}

/// A gain percentage on a tinted pill, as the web's badge variant.
private struct PercentBadge: View {
    @Environment(AppModel.self) private var app
    let value: Decimal?

    var body: some View {
        let color = GainText.color(for: value)
        Text(app.formatter.percent(value))
            .monospacedDigit()
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .frame(minWidth: 60)
            .background(Capsule().fill(color.opacity(0.12)))
    }
}
