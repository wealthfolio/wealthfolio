import SwiftUI
import WealthfolioKit

/// Launch → (first run) onboarding → tabs.
struct RootView: View {
    @Environment(AppModel.self) private var app

    var body: some View {
        switch app.phase {
        case .launching:
            ProgressView(L10n.t("native:loading"))
        case .failed(let message):
            ErrorStateView(message: message) {
                Task { await app.start() }
            }
        case .onboarding:
            OnboardingView()
        case .ready:
            MainTabView()
        }
    }
}

enum AppTab: Hashable {
    case dashboard, insights, holdings, activities, more
}

/// The web phone app's tab bar: Dashboard, Insights, Holdings, Activities and
/// More. On a phone the bar shows icons only; each keeps its name for
/// VoiceOver, and the iPad sidebar shows the names.
struct MainTabView: View {
    @State private var selection: AppTab = .dashboard

    var body: some View {
        // Standard TabView: Liquid Glass tab bar on iOS 26, sidebar-adaptable on iPad and Mac.
        TabView(selection: $selection) {
            Tab(value: AppTab.dashboard) {
                NavigationStack { DashboardView() }
            } label: {
                TabLabel(L10n.t("common:dashboard"), systemImage: "chart.pie")
            }
            Tab(value: AppTab.insights) {
                NavigationStack { InsightsView() }
            } label: {
                TabLabel(L10n.t("common:insights"), systemImage: "chart.bar.xaxis")
            }
            Tab(value: AppTab.holdings) {
                NavigationStack { HoldingsView() }
            } label: {
                TabLabel(L10n.t("common:holdings"), systemImage: "square.stack.3d.up")
            }
            Tab(value: AppTab.activities) {
                NavigationStack { ActivitiesView() }
            } label: {
                TabLabel(L10n.t("common:activities"), systemImage: "arrow.left.arrow.right")
            }
            Tab(value: AppTab.more) {
                NavigationStack { MoreView() }
            } label: {
                TabLabel(L10n.t("common:layout.more"), systemImage: "circle.grid.2x2")
            }
        }
        .tabViewStyle(.sidebarAdaptable)
    }
}

/// An icon-only tab on a phone; icon and name where there is room.
private struct TabLabel: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    let title: String
    let systemImage: String

    init(_ title: String, systemImage: String) {
        self.title = title
        self.systemImage = systemImage
    }

    var body: some View {
        if sizeClass == .compact {
            Image(systemName: systemImage)
                .accessibilityLabel(Text(verbatim: title))
        } else {
            Label(title, systemImage: systemImage)
        }
    }
}

enum InsightsPage: Hashable {
    case overview, performance, income, spending
}

/// The web's Insights: Overview, Performance, Income and Spending.
struct InsightsView: View {
    @State private var page: InsightsPage = .performance

    var body: some View {
        PagedView(selection: $page) {
            NotInNativeView(title: L10n.t("insights:insights.tab_overview"), systemImage: "chart.pie")
                .tag(InsightsPage.overview)
            PerformanceView().tag(InsightsPage.performance)
            NotInNativeView(title: L10n.t("insights:insights.tab_income"), systemImage: "banknote")
                .tag(InsightsPage.income)
            NotInNativeView(title: L10n.t("dashboard:tabs.spending"), systemImage: "cart")
                .tag(InsightsPage.spending)
        }
        .navigationTitle(L10n.t("common:insights"))
        .toolbarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                ChipPicker(
                    options: [
                        (value: InsightsPage.overview, label: L10n.t("insights:insights.tab_overview")),
                        (value: InsightsPage.performance, label: L10n.t("insights:insights.tab_performance")),
                        (value: InsightsPage.income, label: L10n.t("insights:insights.tab_income")),
                        (value: InsightsPage.spending, label: L10n.t("dashboard:tabs.spending")),
                    ],
                    selection: $page,
                    compact: true
                )
            }
        }
    }
}

/// The web phone app's More menu: the destinations without a tab.
struct MoreView: View {
    var body: some View {
        List {
            Section {
                NavigationLink {
                    NotInNativeView(title: L10n.t("common:goals"), systemImage: "target")
                        .navigationTitle(L10n.t("common:goals"))
                } label: {
                    Label(L10n.t("common:goals"), systemImage: "target")
                }
                NavigationLink {
                    NotInNativeView(title: L10n.t("common:assistant"), systemImage: "sparkles")
                        .navigationTitle(L10n.t("common:assistant"))
                } label: {
                    Label(L10n.t("common:assistant"), systemImage: "sparkles")
                }
                NavigationLink {
                    NotInNativeView(title: L10n.t("common:connect"), systemImage: "link")
                        .navigationTitle(L10n.t("common:connect"))
                } label: {
                    Label(L10n.t("common:connect"), systemImage: "link")
                }
            }
            Section {
                NavigationLink { AccountsView() } label: {
                    Label(L10n.t("native:accounts"), systemImage: "building.columns")
                }
                NavigationLink { SettingsView() } label: {
                    Label(L10n.t("common:settings"), systemImage: "gearshape")
                }
            }
        }
        .tint(Theme.foreground)
        .signaturePage()
        .navigationTitle(L10n.t("common:layout.more"))
    }
}
