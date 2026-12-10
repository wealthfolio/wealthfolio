import SwiftUI
import WealthfolioBridge
import WealthfolioKit

enum DashboardPage: Hashable {
    case investments, netWorth, spending
}

/// The web phone dashboard: Investments, Net Worth and Spending side by side,
/// switched by swiping or by the pill in the header.
struct DashboardView: View {
    @Environment(AppModel.self) private var app
    @State private var page: DashboardPage = .investments
    @State private var netWorth = NetWorthModel()

    var body: some View {
        PagedView(selection: $page) {
            InvestmentsDashboard().tag(DashboardPage.investments)
            NetWorthDashboard(model: netWorth).tag(DashboardPage.netWorth)
            NotInNativeView(title: L10n.t("dashboard:tabs.spending"), image: "ph-hand-coins")
                .tag(DashboardPage.spending)
        }
        .navigationTitle(L10n.t("dashboard:title"))
        .toolbarTitleDisplayMode(.inline)
        // Net Worth loads with the dashboard, not when its page first shows:
        // a page that swaps its spinner for content mid-swipe stops the swipe
        // short of its page.
        .task(id: TaskKey(version: app.dataVersion, period: netWorth.period)) {
            guard let core = app.core else { return }
            await netWorth.load(core: core)
        }
        .toolbar {
            PageSwitcherItem(
                options: [
                    (DashboardPage.investments, L10n.t("dashboard:tabs.investments"), "ph-trend-up"),
                    (DashboardPage.netWorth, L10n.t("dashboard:tabs.net_worth"), "ph-wallet"),
                    (DashboardPage.spending, L10n.t("dashboard:tabs.spending"), "ph-hand-coins"),
                ],
                selection: $page
            )
        }
    }
}

private struct TaskKey: Equatable {
    let version: Int
    let period: ChartPeriod
}

/// Total value, period gain and return, value history, accounts; with room,
/// as in the desktop app, accounts and the largest holdings side by side
/// under the chart.
struct InvestmentsDashboard: View {
    @Environment(AppModel.self) private var app
    @State private var model = DashboardModel()
    @State private var width: CGFloat = 0

    /// The web switches to two columns once its content area, inside its
    /// 40-point margins, fits 53rem.
    private var isWide: Bool { width >= 848 + 80 }

    var body: some View {
        content
            .background(PageBackground())
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .refreshable { await app.refresh() }
            .task(id: TaskKey(version: app.dataVersion, period: model.period)) {
                guard let core = app.core else { return }
                await model.load(core: core)
            }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: ChartPeriod
    }

    @ViewBuilder private var content: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { snapshot in
            ScrollView {
                if isWide {
                    wide(snapshot, period: $model.period)
                } else {
                    compact(snapshot, period: $model.period)
                }
            }
        }
    }

    private func compact(_ snapshot: DashboardSnapshot, period: Binding<ChartPeriod>) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            header(snapshot)
                .padding(.horizontal, Theme.pageInset)
                .padding(.top, 8)

            // The wash under the chart is the dashboard's signature:
            // the gain color, or the loss color when the total is negative.
            VStack(spacing: 12) {
                chart(snapshot)
                    .frame(height: 240)
                PeriodPicker(period: period)
                    .padding(.horizontal, Theme.pageInset)
            }
            .padding(.top, 12)
            .padding(.bottom, 40)
            .background(ChartWash(negative: snapshot.valuation.totalValue < 0))

            accounts(snapshot)
                .padding(.horizontal, Theme.pageInset)
                .padding(.bottom, 24)
        }
    }

    /// The desktop layout: a wider chart, the period chips centred under it,
    /// then accounts beside holdings, all over a wash rising from the foot.
    private func wide(_ snapshot: DashboardSnapshot, period: Binding<ChartPeriod>) -> some View {
        let columns = width - 80 - 48
        let side = max(384, columns / 3)
        return VStack(alignment: .leading, spacing: 0) {
            header(snapshot)
                .padding(.horizontal, 32)
                .padding(.top, 8)

            VStack(spacing: 0) {
                chart(snapshot)
                    .frame(height: 260)
                PeriodPicker(period: period)
                    .frame(maxWidth: 560)
                    .padding(.top, 8)

                HStack(alignment: .top, spacing: 48) {
                    accounts(snapshot)
                        .frame(width: columns - side)
                    TopHoldingsCard()
                        .frame(width: side)
                }
                .padding(.horizontal, 40)
                .padding(.top, 48)
                .padding(.bottom, 32)
            }
            .padding(.top, 12)
            .background(RisingWash(negative: snapshot.valuation.totalValue < 0))
        }
        .frame(minHeight: 0, alignment: .top)
    }

    private func chart(_ snapshot: DashboardSnapshot) -> some View {
        ValueChart(
            points: snapshot.history.chartPoints,
            format: { app.formatter.compactAmount($0, currency: snapshot.valuation.baseCurrency) },
            tooltipFormat: { app.formatter.amount($0, currency: snapshot.valuation.baseCurrency) }
        )
    }

    private func header(_ snapshot: DashboardSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Eyebrow("\(L10n.t("dashboard:tabs.investments")) · \(L10n.t("ui:interval.\(Labels.period(model.period))"))")
            HStack(spacing: 6) {
                AmountText(value: snapshot.valuation.totalValue, currency: snapshot.valuation.baseCurrency)
                    .font(.system(size: 36, weight: .regular))
                    .tracking(-0.5)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                InlinePrivacyToggle()
            }
            GainText(
                amount: snapshot.performance.gain,
                percent: snapshot.performance.presentedReturn?.value,
                currency: snapshot.valuation.baseCurrency,
                showsCurrency: false
            )
            .font(.subheadline)
            if snapshot.valuation.valueStatus != .complete {
                Label(L10n.t("native:incomplete_accounts"), ph: "ph-warning-circle", size: 14)
                    .font(.caption)
                    .foregroundStyle(Theme.warning)
            }
            if app.isUpdating {
                Label(L10n.t("native:syncing"), ph: "ph-arrows-clockwise", size: 14)
                    .font(.caption)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    @ViewBuilder private func accounts(_ snapshot: DashboardSnapshot) -> some View {
        if snapshot.accounts.isEmpty {
            ContentUnavailableView {
                EmptyStateLabel(L10n.t("native:no_accounts_title"), icon: "ph-bank")
            } description: {
                Text(L10n.t("native:no_accounts_message"))
            } actions: {
                NavigationLink(L10n.t("native:add_account")) { AccountsView() }
                    .buttonStyle(.glassProminent)
                    .foregroundStyle(Theme.primaryForeground)
            }
            .card()
        } else {
            DashboardAccountsSection(snapshot: snapshot)
        }
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

/// The desktop dashboard's wash: the gain colour (or the loss colour when the
/// total is negative) strongest at the foot, fading out halfway up.
private struct RisingWash: View {
    let negative: Bool

    var body: some View {
        let color = negative ? Theme.loss : Theme.gain
        LinearGradient(
            stops: [
                .init(color: color.opacity(0), location: 0),
                .init(color: color.opacity(0.1), location: 0.5),
                .init(color: color.opacity(0.2), location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
    }
}
