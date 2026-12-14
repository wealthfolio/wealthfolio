import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The web dashboard's holdings card (`top-holdings.tsx`): the largest
/// securities, each with its value and gain, then the rest as stacked
/// avatars. The filter menu picks the gain shown, the order and the name.
struct TopHoldingsCard: View {
    @Environment(AppModel.self) private var app
    let model: InvestmentsModel
    @State private var addsTransaction = false
    @AppStorage("dashboard-holdings-widget-performance-mode") private var mode: TopHoldings.Gain = .pnl
    @AppStorage("holdings-widget-sort-by") private var sortBy: TopHoldings.Order = .value
    @AppStorage("holdings-widget-display-mode") private var display: Display = .symbol

    private static let maxShown = 7
    private static let maxAvatars = 5

    enum Display: String, CaseIterable {
        case symbol, name
    }

    var body: some View {
        VStack(spacing: 10) {
            header
            content
        }
        .sheet(isPresented: $addsTransaction) {
            NavigationStack {
                ActivityFormView(existing: nil) { app.noteLocalChange() }
            }
        }
    }

    private var header: some View {
        CardTitle(L10n.t("dashboard:holdings.title")) {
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
                Text(L10n.t("dashboard:holdings.perf_daily_change")).tag(TopHoldings.Gain.daily)
                Text(L10n.t("holdings:unrealized_pnl")).tag(TopHoldings.Gain.unrealized)
                Text(L10n.t("dashboard:holdings.perf_total_pnl")).tag(TopHoldings.Gain.pnl)
                Text(L10n.t("dashboard:holdings.perf_total_return")).tag(TopHoldings.Gain.return)
            }
            .pickerStyle(.inline)
            Picker(L10n.t("dashboard:holdings.filter_sort_by"), selection: $sortBy) {
                Text(L10n.t("dashboard:holdings.sort_total_value")).tag(TopHoldings.Order.value)
                Text(L10n.t("dashboard:holdings.sort_gain")).tag(TopHoldings.Order.gain)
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
        if let holdings = model.holdings.value {
            if let notice = holdings.notice {
                Text(L10n.t(notice == .unavailable ? "holdings:scope_unavailable" : "holdings:scope_updating"))
                    .font(.subheadline)
                    .foregroundStyle(Theme.mutedForeground)
                    .card()
            } else {
                list(holdings.ordered(by: sortBy, gain: mode))
                    .opacity(model.holdings.isStale ? 0.5 : 1)
            }
        } else if let message = model.holdings.errorMessage {
            PartError(title: L10n.t("holdings:scope_unavailable"), message: message) { app.noteLocalChange() }
        } else {
            ProgressView()
                .frame(maxWidth: .infinity, minHeight: 120)
                .card()
        }
    }

    @ViewBuilder private func list(_ all: [HoldingRecord]) -> some View {
        // Eight fit as well as seven and a "+1 more" row.
        let shown = all.count == Self.maxShown + 1 ? all : Array(all.prefix(Self.maxShown))
        let rest = Array(all.dropFirst(shown.count))
        if all.isEmpty {
            VStack(spacing: 8) {
                Text(L10n.t("dashboard:holdings.no_holdings"))
                    .foregroundStyle(Theme.foreground)
                Button(L10n.t("dashboard:holdings.add_first_transaction")) { addsTransaction = true }
                    .buttonStyle(.plain)
                    .font(.footnote)
                    .foregroundStyle(Theme.mutedForeground)
            }
            .font(.subheadline)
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
                    if holding.id != shown.last?.id || !rest.isEmpty { Hairline() }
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
        let name = holding.name?.trimmingCharacters(in: .whitespaces) ?? ""
        let title = display == .name && !name.isEmpty ? name : symbol
        let gain = TopHoldings.gain(mode, of: holding)
        return HStack(spacing: 12) {
            HoldingAvatar(holding: holding)
                .scaleEffect(0.8)
                .frame(width: 32, height: 32)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                    .lineLimit(1)
                Text(verbatim: holding.option.map(contract) ?? shares(holding.quantity))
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
        .accessibilityElement(children: .combine)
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

    /// "Jan 16, 2027 $150 CALL", under the underlying's symbol.
    private func contract(_ option: OptionContract) -> String {
        let strike = option.strike.formatted(
            .number.precision(.fractionLength(0...4)).locale(app.formatter.locale)
        )
        return [app.formatter.date(CalendarDay(option.expiration)), strike, option.isCall ? "CALL" : "PUT"]
            .joined(separator: " ")
    }

    private func shares(_ quantity: Decimal) -> String {
        if app.hidesAmounts { return L10n.t("native:holding_shares", ValueFormatter.maskedAmount) }
        let text = quantity.formatted(.number.precision(.fractionLength(0...3)))
        return L10n.t(quantity == 1 ? "native:holding_share" : "native:holding_shares", text)
    }

    /// The ticker without its exchange suffix, as the web shows it.
    static func symbolLabel(_ holding: HoldingRecord) -> String {
        if let option = holding.option { return option.underlying }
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
