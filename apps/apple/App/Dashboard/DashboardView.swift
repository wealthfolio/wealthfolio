import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The raw values are the web's, which remembers the last page the same way.
enum DashboardPage: String, Hashable {
    case investments
    case netWorth = "net-worth"
    case spending
}

/// Investments, Net Worth and, when it is turned on, Spending side by side,
/// switched by swiping or by the pill in the header. The three share a period.
struct DashboardView: View {
    @Environment(AppModel.self) private var app

    var body: some View {
        if let core = app.core {
            DashboardPages(core: core)
        }
    }
}

private struct DashboardPages: View {
    @Environment(AppModel.self) private var app
    @Environment(\.scenePhase) private var scenePhase
    let core: any WealthfolioCoreProtocol
    @AppStorage("dashboard-tab") private var page: DashboardPage = .investments
    @AppStorage("spending-compare") private var comparesSpending = false
    @State private var periods: DashboardPeriodModel
    @State private var investments = InvestmentsModel()
    @State private var netWorth = NetWorthModel()
    @State private var spending = SpendingModel()
    @State private var addsTransaction = false
    @State private var drawsNeighbours = false

    init(core: any WealthfolioCoreProtocol) {
        self.core = core
        _periods = State(initialValue: DashboardPeriodModel(core: core))
    }

    private var showsSpending: Bool { spending.isEnabled == true }

    /// The page on screen: Investments when the saved one is turned off.
    private var selection: Binding<DashboardPage> {
        Binding {
            page == .spending && !showsSpending ? .investments : page
        } set: {
            page = $0
        }
    }

    var body: some View {
        Group {
            // Which pages there are comes first, so the last one seen opens
            // without passing through another.
            if spending.isEnabled == nil {
                PageBackground()
            } else {
                pagedView
            }
        }
        .navigationTitle(L10n.t("dashboard:title"))
        .toolbarTitleDisplayMode(.inline)
        .pageHeader(pages, selection: selection) {
            if selection.wrappedValue == .investments, !(investments.portfolios.value ?? []).isEmpty {
                PortfolioFilterMenu(model: investments)
            }
            actions
        }
        .sheet(isPresented: $addsTransaction) {
            NavigationStack {
                ActivityFormView(existing: nil) { app.noteLocalChange() }
            }
        }
        .alert(L10n.t("dashboard:portfolio_filter.unavailable"), isPresented: Bindable(investments).lostPortfolio) {}
        // Every page loads with the dashboard, not when it first shows: a page
        // that swaps its spinner for content mid-swipe stops the swipe short.
        .task(id: app.dataVersion) {
            periods.refresh()
            async let portfolios: Void = investments.loadPortfolios(core: core)
            async let goals: Void = investments.loadGoals(core: core)
            async let summary: Void = netWorth.loadSummary(core: core)
            async let setting: Void = spending.loadSetting(core: core)
            _ = await (portfolios, goals, summary, setting)
        }
        .task(id: Scoped(app.dataVersion, investments.portfolioId)) {
            async let valuation: Void = investments.loadValuation(core: core)
            async let holdings: Void = investments.loadHoldings(core: core)
            _ = await (valuation, holdings)
        }
        .task(id: Scoped(app.dataVersion, investments.portfolioId, periods.investments)) {
            await investments.load(period: periods.investments, core: core)
        }
        .task(id: Scoped(app.dataVersion, nil, periods.netWorth)) {
            await netWorth.load(period: periods.netWorth, core: core)
        }
        .task(id: SpendingScope(version: app.dataVersion, isEnabled: showsSpending, period: periods.spending)) {
            guard showsSpending else { return }
            await spending.load(period: periods.spending, core: core)
        }
        .task(id: BudgetScope(
            version: app.dataVersion,
            isEnabled: showsSpending,
            month: spending.budgetMonth(for: periods.spending)
        )) {
            guard showsSpending else { return }
            await spending.loadBudget(month: spending.budgetMonth(for: periods.spending), core: core)
        }
        // Once the page on screen is drawn, so the others don't hold it up.
        .task(id: showsFigures) {
            guard showsFigures, !drawsNeighbours else { return }
            try? await Task.sleep(for: .milliseconds(250))
            if !Task.isCancelled { drawsNeighbours = true }
        }
        .onChange(of: periods.spending) { spending.pick(month: nil) }
        // The app may come back on another day.
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { periods.refresh() }
        }
    }

    /// The page on screen has its figures, or will not get them.
    private var showsFigures: Bool {
        switch selection.wrappedValue {
        case .investments: !investments.history.isWaiting && !investments.valuation.isWaiting
        case .netWorth: !netWorth.period.isWaiting && !netWorth.summary.isWaiting
        case .spending: !spending.overview.isWaiting
        }
    }

    private var pagedView: some View {
        PagedView(selection: selection, drawsNeighbours: drawsNeighbours) {
            InvestmentsPage(model: investments, periods: periods).tag(DashboardPage.investments)
            NetWorthPage(model: netWorth, periods: periods).tag(DashboardPage.netWorth)
            if showsSpending {
                SpendingPage(model: spending, periods: periods, compares: comparesSpending)
                    .tag(DashboardPage.spending)
            }
        }
    }

    private var pages: [(value: DashboardPage, label: String, icon: String)] {
        var pages = [
            (DashboardPage.investments, L10n.t("dashboard:tabs.investments"), "ph-trend-up"),
            (DashboardPage.netWorth, L10n.t("dashboard:tabs.net_worth"), "ph-wallet"),
        ]
        if showsSpending {
            pages.append((.spending, L10n.t("dashboard:tabs.spending"), "ph-hand-coins"))
        }
        return pages
    }

    /// The page's actions. Broker and device sync, the health center and adding
    /// assets are left out until this app has them.
    private var actions: some View {
        Menu {
            if selection.wrappedValue == .spending {
                Toggle(isOn: $comparesSpending) {
                    Label(L10n.t("spending:tabContent.comparePriorPeriod"), ph: "ph-chart-bar", size: 18)
                }
            }
            if selection.wrappedValue != .netWorth {
                Button { addsTransaction = true } label: {
                    Label(L10n.t("common:component.add_transaction"), ph: "ph-plus", size: 18)
                }
            }
            Section(asOf ?? "") {
                Button { Task { await app.refresh() } } label: {
                    Label(
                        L10n.t(app.isUpdating ? "dashboard:update.updating_quotes" : "dashboard:actions.update_prices"),
                        ph: "ph-arrows-clockwise",
                        size: 18
                    )
                }
                if selection.wrappedValue == .investments {
                    Button { Task { await app.rebuildHistory() } } label: {
                        Label(L10n.t("dashboard:actions.rebuild_full_history"), ph: "ph-clock-counter-clockwise", size: 18)
                    }
                }
            }
            .disabled(app.isUpdating)
        } label: {
            PhIcon("ph-dots-three-vertical", size: 18)
                .foregroundStyle(Theme.foreground)
                .headerButtonLabel()
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .accessibilityLabel(L10n.t("common:layout.more_options"))
        .help(L10n.t("common:layout.more_options"))
    }

    /// When the value on screen was last worked out.
    private var asOf: String? {
        guard let instant = investments.valuation.value?.valuation.sourceDataAsOf,
              let text = app.formatter.dateTime(instant: instant, in: app.timeZone)
        else { return nil }
        return "\(L10n.t("dashboard:update.as_of")) \(text)"
    }

    private struct Scoped: Equatable {
        let version: Int
        let portfolioId: String?
        let period: PortfolioPeriod?

        init(_ version: Int, _ portfolioId: String?, _ period: PortfolioPeriod? = nil) {
            self.version = version
            self.portfolioId = portfolioId
            self.period = period
        }
    }

    private struct SpendingScope: Equatable {
        let version: Int
        let isEnabled: Bool
        let period: SpendingPeriod
    }

    private struct BudgetScope: Equatable {
        let version: Int
        let isEnabled: Bool
        let month: String
    }
}

/// Limits Investments to a saved portfolio.
private struct PortfolioFilterMenu: View {
    let model: InvestmentsModel

    var body: some View {
        Menu {
            Picker(
                L10n.t("dashboard:portfolio_filter.choose"),
                selection: Binding { model.portfolioId } set: { model.select(portfolioId: $0) }
            ) {
                Text(L10n.t("common:component.all_accounts")).tag(String?.none)
                ForEach(model.portfolios.value ?? [], id: \.id) { portfolio in
                    Text(verbatim: portfolio.name).tag(Optional(portfolio.id))
                }
            }
            .pickerStyle(.inline)
        } label: {
            PhIcon("ph-list-filter", size: 18)
                .foregroundStyle(model.portfolioId == nil ? Theme.foreground : Theme.investments)
                .headerButtonLabel()
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .accessibilityLabel(L10n.t("dashboard:portfolio_filter.choose"))
        .accessibilityValue(model.portfolio?.name ?? L10n.t("common:component.all_accounts"))
        .help(L10n.t("dashboard:portfolio_filter.choose"))
        .sensoryFeedback(.selection, trigger: model.portfolioId)
    }
}
