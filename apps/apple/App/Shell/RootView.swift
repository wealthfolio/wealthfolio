import SwiftUI
import WealthfolioKit

/// Launch → (first run) onboarding → tabs, or the desktop sidebar on a Mac.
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
        case .chooseProfile(let profiles):
            ProfileChooserView(profiles: profiles)
        case .unlock(let profile, let message):
            UnlockProfileView(profile: profile, message: message)
                .id(profile.id)
        case .onboarding:
            OnboardingView()
        case .ready:
            #if os(macOS)
            DesktopShell()
            #else
            if UIDevice.current.userInterfaceIdiom == .pad {
                DesktopShell()
            } else {
                MainTabView()
            }
            #endif
        }
    }
}

enum AppTab: Hashable {
    case dashboard, insights, holdings, activities, more
}

/// The web phone app's tab bar: Dashboard, Insights, Holdings, Activities and
/// More, with its Phosphor icons. On a phone the bar shows icons only, each
/// keeping its name for VoiceOver, and More opens a drawer; the iPad sidebar
/// shows the names and lists More's destinations.
struct MainTabView: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(AddonHost.self) private var addons
    @State private var selection: AppTab = .dashboard
    @State private var showsMore = false
    /// What the More tab shows after a pick from the drawer.
    @State private var moreDestination: MoreDestination?

    /// On a phone, More opens the drawer instead of a tab of its own.
    private var tabSelection: Binding<AppTab> {
        Binding {
            selection
        } set: { tab in
            if tab == .more, sizeClass == .compact {
                showsMore = true
            } else {
                selection = tab
            }
        }
    }

    var body: some View {
        // Standard TabView: Liquid Glass tab bar on iOS 26, sidebar-adaptable on iPad and Mac.
        TabView(selection: tabSelection) {
            Tab(value: AppTab.dashboard) {
                NavigationStack { DashboardView() }
            } label: {
                TabLabel(L10n.t("common:dashboard"), image: "ph-insights")
            }
            Tab(value: AppTab.insights) {
                NavigationStack { InsightsView() }
            } label: {
                TabLabel(L10n.t("common:insights"), image: "ph-dashboard")
            }
            Tab(value: AppTab.holdings) {
                NavigationStack { HoldingsView() }
            } label: {
                TabLabel(L10n.t("common:holdings"), image: "ph-holdings")
            }
            Tab(value: AppTab.activities) {
                NavigationStack { ActivitiesView() }
            } label: {
                TabLabel(L10n.t("common:activities"), image: "ph-activities")
            }
            Tab(value: AppTab.more) {
                NavigationStack {
                    if sizeClass == .compact, let moreDestination {
                        moreDestination.screen
                    } else {
                        MoreView()
                    }
                }
                .id(moreDestination)
            } label: {
                TabLabel(L10n.t("common:layout.more"), image: "ph-more")
            }
        }
        .tabViewStyle(.sidebarAdaptable)
        .onChange(of: addons.appRouteRequest) { _, route in
            guard let route else { return }
            addons.appRouteRequest = nil
            open(appRoute: route)
        }
        .sheet(isPresented: $showsMore) {
            MoreDrawer(
                destinations: MoreDestination.all(addonPages: addons.pages),
                current: selection == .more ? moreDestination : nil
            ) { destination in
                moreDestination = destination
                selection = .more
                showsMore = false
            }
        }
    }
}

extension MainTabView {
    /// An add-on linking to one of the app's screens (`ctx.api.navigation`):
    /// the screens this app has open; others stay where they are.
    func open(appRoute route: String) {
        let path = route.split(separator: "?").first.map(String.init) ?? route
        let first = path.split(separator: "/").first.map(String.init) ?? "dashboard"
        switch first {
        case "dashboard": selection = .dashboard
        case "insights", "performance", "income": selection = .insights
        case "holdings": selection = .holdings
        case "activities": selection = .activities
        case "settings":
            moreDestination = .settings
            selection = .more
        default: break
        }
    }
}

/// An icon-only tab on a phone; icon and name where there is room.
private struct TabLabel: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    let title: String
    let image: String

    init(_ title: String, image: String) {
        self.title = title
        self.image = image
    }

    var body: some View {
        if sizeClass == .compact {
            Image(image)
                .accessibilityLabel(Text(verbatim: title))
        } else {
            Label(title, image: image)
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
            NotInNativeView(title: L10n.t("insights:insights.tab_overview"), image: "ph-chart-pie")
                .tag(InsightsPage.overview)
            PerformanceView().tag(InsightsPage.performance)
            NotInNativeView(title: L10n.t("insights:insights.tab_income"), image: "ph-hand-coins")
                .tag(InsightsPage.income)
            NotInNativeView(title: L10n.t("dashboard:tabs.spending"), image: "ph-wallet")
                .tag(InsightsPage.spending)
        }
        .navigationTitle(L10n.t("common:insights"))
        .toolbarTitleDisplayMode(.inline)
        .pageHeader(
            [
                (InsightsPage.overview, L10n.t("insights:insights.tab_overview"), "ph-chart-pie"),
                (InsightsPage.performance, L10n.t("insights:insights.tab_performance"), "ph-trend-up"),
                (InsightsPage.income, L10n.t("insights:insights.tab_income"), "ph-hand-coins"),
                (InsightsPage.spending, L10n.t("dashboard:tabs.spending"), "ph-wallet"),
            ],
            selection: $page
        )
    }
}

/// The destinations without a tab, in the web phone app's More menu.
enum MoreDestination: Hashable, Identifiable {
    case goals, assistant, connect, settings
    /// A page an add-on put in the menu.
    case addon(AddonPageLink)

    static let builtIn: [MoreDestination] = [.goals, .assistant, .connect, .settings]

    /// The built-in destinations, then the add-on pages, as in the web's menu.
    @MainActor
    static func all(addonPages: [AddonPageLink]) -> [MoreDestination] {
        builtIn + addonPages.map(MoreDestination.addon)
    }

    var id: String {
        switch self {
        case .goals: "goals"
        case .assistant: "assistant"
        case .connect: "connect"
        case .settings: "settings"
        case .addon(let page): "addon:\(page.id)"
        }
    }

    var title: String {
        switch self {
        case .goals: L10n.t("common:goals")
        case .assistant: L10n.t("common:assistant")
        case .connect: L10n.t("common:connect")
        case .settings: L10n.t("common:settings")
        case .addon(let page): page.title
        }
    }

    var image: String {
        switch self {
        case .goals: "ph-goals"
        case .assistant: "ph-assistant"
        case .connect: "ph-connect"
        case .settings: "ph-settings"
        case .addon: "ph-addons"
        }
    }

    @MainActor @ViewBuilder
    var screen: some View {
        switch self {
        case .settings:
            SettingsView()
        case .addon(let page):
            AddonPageView(href: page.href)
        case .goals, .assistant, .connect:
            NotInNativeView(title: title, image: image)
                .navigationTitle(title)
        }
    }
}

/// The web phone app's More drawer: a card from the bottom edge with a big
/// title, a round close button and one row per destination.
private struct MoreDrawer: View {
    let destinations: [MoreDestination]
    let current: MoreDestination?
    let select: (MoreDestination) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var height: CGFloat = 440

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(L10n.t("common:layout.more"))
                    .font(Theme.text2XL.weight(.semibold))
                Spacer()
                Button {
                    dismiss()
                } label: {
                    PhIcon("ph-x", size: 18)
                        .frame(width: 44, height: 44)
                        .background(Circle().fill(Theme.secondary))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.t("common:layout.close_more_menu"))
            }
            .padding(.top, 28)
            .padding(.bottom, 8)

            ForEach(destinations) { destination in
                Button {
                    select(destination)
                } label: {
                    HStack(spacing: 16) {
                        Image(destination.image)
                            .resizable()
                            .frame(width: 28, height: 28)
                        Text(verbatim: destination.title)
                            .font(Theme.textXL.weight(.semibold))
                        Spacer()
                        PhIcon("ph-caret-right", size: 18)
                            .foregroundStyle(Theme.mutedForeground.opacity(0.5))
                    }
                    .frame(height: 64)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(destination == current ? .isSelected : [])
                if destination != destinations.last {
                    Divider().overlay(Theme.border)
                }
            }
        }
        .foregroundStyle(Theme.foreground)
        .padding(.horizontal, 24)
        .padding(.bottom, 12)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        .presentationDetents([.height(height)])
        .presentationDragIndicator(.visible)
        .presentationBackground(Theme.card)
        .presentationCornerRadius(32)
    }
}

/// More's destinations as a list, for the iPad and Mac sidebar.
struct MoreView: View {
    @Environment(AddonHost.self) private var addons

    var body: some View {
        List(MoreDestination.all(addonPages: addons.pages)) { destination in
            Group {
                NavigationLink {
                    destination.screen
                } label: {
                    Label(destination.title, ph: destination.image, size: 22)
                }
            }
            .themeRows()
        }
        .tint(Theme.foreground)
        .themePage()
        .navigationTitle(L10n.t("common:layout.more"))
    }
}
