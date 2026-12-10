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
    case dashboard, holdings, activities, performance, settings
}

struct MainTabView: View {
    @State private var selection: AppTab = .dashboard

    var body: some View {
        // Standard TabView: Liquid Glass tab bar on iOS 26, sidebar-adaptable on iPad and Mac.
        TabView(selection: $selection) {
            Tab(L10n.t("native:tab.dashboard"), systemImage: "chart.pie", value: AppTab.dashboard) {
                NavigationStack { DashboardView() }
            }
            Tab(L10n.t("native:tab.holdings"), systemImage: "square.stack.3d.up", value: AppTab.holdings) {
                NavigationStack { HoldingsView() }
            }
            Tab(L10n.t("native:tab.activities"), systemImage: "list.bullet.rectangle", value: AppTab.activities) {
                NavigationStack { ActivitiesView() }
            }
            Tab(L10n.t("native:performance"), systemImage: "chart.line.uptrend.xyaxis", value: AppTab.performance) {
                NavigationStack { PerformanceView() }
            }
            Tab(L10n.t("native:tab.settings"), systemImage: "gearshape", value: AppTab.settings) {
                NavigationStack { SettingsView() }
            }
        }
        .tabViewStyle(.sidebarAdaptable)
    }
}
