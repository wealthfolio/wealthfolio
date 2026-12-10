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
            NotInNativeView(title: L10n.t("dashboard:tabs.spending"), systemImage: "cart")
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
            ToolbarItem(placement: .principal) {
                ChipPicker(
                    options: [
                        (value: DashboardPage.investments, label: L10n.t("dashboard:tabs.investments")),
                        (value: DashboardPage.netWorth, label: L10n.t("dashboard:tabs.net_worth")),
                        (value: DashboardPage.spending, label: L10n.t("dashboard:tabs.spending")),
                    ],
                    selection: $page,
                    compact: true
                )
            }
        }
    }
}

private struct TaskKey: Equatable {
    let version: Int
    let period: ChartPeriod
}

/// Total value, period gain and return, value history, accounts.
struct InvestmentsDashboard: View {
    @Environment(AppModel.self) private var app
    @State private var model = DashboardModel()

    var body: some View {
        content
            .background(PageBackground())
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
                VStack(alignment: .leading, spacing: 0) {
                    header(snapshot)
                        .padding(.horizontal, Theme.pageInset)
                        .padding(.top, 8)

                    // The wash under the chart is the dashboard's signature:
                    // the gain color, or the loss color when the total is negative.
                    VStack(spacing: 12) {
                        ValueChart(
                            points: snapshot.history.chartPoints,
                            format: { app.formatter.compactAmount($0, currency: snapshot.valuation.baseCurrency) }
                        )
                        .frame(height: 240)
                        PeriodPicker(period: $model.period)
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
        }
    }

    private func header(_ snapshot: DashboardSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Eyebrow("\(L10n.t("dashboard:total_value")) · \(Labels.period(model.period))")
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
                currency: snapshot.valuation.baseCurrency
            )
            .font(.subheadline)
            if snapshot.valuation.valueStatus != .complete {
                Label(L10n.t("native:incomplete_accounts"), systemImage: "exclamationmark.circle")
                    .font(.caption)
                    .foregroundStyle(Theme.warning)
            }
            if app.isUpdating {
                Label(L10n.t("native:syncing"), systemImage: "arrow.triangle.2.circlepath")
                    .font(.caption)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    @ViewBuilder private func accounts(_ snapshot: DashboardSnapshot) -> some View {
        if snapshot.accounts.isEmpty {
            ContentUnavailableView {
                Label(L10n.t("native:no_accounts_title"), systemImage: "building.columns")
            } description: {
                Text(L10n.t("native:no_accounts_message"))
            } actions: {
                NavigationLink(L10n.t("native:add_account")) { AccountsView() }
                    .buttonStyle(.glassProminent)
                    .foregroundStyle(Theme.primaryForeground)
            }
            .card()
        } else {
            VStack(spacing: 8) {
                SectionTitle(L10n.t("dashboard:accounts"))
                    .padding(.bottom, 4)
                ForEach(snapshot.accounts) { row in
                    NavigationLink {
                        AccountDetailView(accountId: row.account.id)
                    } label: {
                        DashboardAccountRowView(row: row, baseCurrency: snapshot.valuation.baseCurrency)
                            .card()
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

private struct DashboardAccountRowView: View {
    let row: DashboardAccountRow
    let baseCurrency: String

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 3) {
                Text(row.account.name)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                    .lineLimit(1)
                Text(Labels.accountType(row.account.accountType))
                    .font(.subheadline)
                    .foregroundStyle(Theme.mutedForeground)
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 3) {
                AmountText(value: row.value?.totalValueBase, currency: baseCurrency)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                GainText(
                    amount: row.performance?.gain,
                    percent: row.performance?.presentedReturn?.value,
                    currency: row.performance?.currency ?? baseCurrency
                )
                .font(.footnote)
            }
            .layoutPriority(1)
            Image(systemName: "chevron.forward")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(Theme.mutedForeground.opacity(0.6))
                .accessibilityHidden(true)
        }
    }
}
