import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// A place the desktop sidebar opens: one of the tabs, or a page the phone
/// keeps under More.
enum DesktopDestination: Hashable {
    case tab(AppTab)
    case page(MoreDestination)

    static let builtIn: [DesktopDestination] = [
        .tab(.dashboard), .tab(.insights), .tab(.holdings), .tab(.activities), .page(.goals), .page(.assistant),
    ]

    var title: String {
        switch self {
        case .tab(.dashboard): L10n.t("common:dashboard")
        case .tab(.insights): L10n.t("common:insights")
        case .tab(.holdings): L10n.t("common:holdings")
        case .tab(.activities): L10n.t("common:activities")
        case .tab(.more): L10n.t("common:layout.more")
        case .page(let page): page.title
        }
    }

    /// The desktop sidebar's icons (`app-navigation.tsx`), which swap the
    /// phone's Dashboard and Insights glyphs.
    var image: String {
        switch self {
        case .tab(.dashboard): "ph-insights"
        case .tab(.insights): "ph-dashboard"
        case .tab(.holdings): "ph-holdings"
        case .tab(.activities): "ph-activities"
        case .tab(.more): "ph-more"
        // Connect is not in this app yet, so it is never signed in.
        case .page(.connect): "ph-cloud-off"
        case .page(let page): page.image
        }
    }

    @MainActor @ViewBuilder
    var screen: some View {
        switch self {
        case .tab(.dashboard): DashboardView()
        case .tab(.insights): InsightsView()
        case .tab(.holdings): HoldingsView()
        case .tab(.activities): ActivitiesView()
        case .tab(.more): MoreView()
        case .page(let page): page.screen
        }
    }
}

/// A screen the launcher opens on top of a destination.
enum DesktopDetail: Hashable {
    /// A holding among all accounts, as the launcher and the Holdings list show it.
    case holding(HoldingRecord)
    case account(String)
    case accounts

    @MainActor @ViewBuilder
    var screen: some View {
        switch self {
        case .holding(let holding): HoldingDetailView(holding: holding, scope: .all)
        case .account(let id): AccountDetailView(accountId: id)
        case .accounts: AccountsView()
        }
    }
}

/// The desktop and iPad layout (`app-sidebar.tsx`): a narrow icon rail with the
/// logo and search on top, the main pages, add-on pages, then Connect,
/// Settings and the profile at the foot, and a toggle that widens it to show
/// names.
struct DesktopShell: View {
    @Environment(AppModel.self) private var app
    @Environment(AddonHost.self) private var addons
    @State private var place = Place(destination: .tab(.dashboard))
    @State private var showsLauncher = false
    @State private var addsTransaction = false

    /// What the page area shows. A new place starts a new stack of screens.
    private struct Place {
        let id = UUID()
        let destination: DesktopDestination
        var detail: DesktopDetail?
    }

    private var selection: Binding<DesktopDestination> {
        Binding {
            place.destination
        } set: { destination in
            if destination != place.destination || place.detail != nil { open(destination) }
        }
    }

    var body: some View {
        HStack(spacing: 0) {
            NavigationRail(selection: selection) { showsLauncher = true }
            PageStack(root: place.destination, detail: place.detail)
                .id(place.id)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(PageBackground())
        #if os(macOS)
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        #endif
        .background {
            // ⌘K belongs to the search button.
            Button(L10n.t("common:search")) { showsLauncher = true }
                .keyboardShortcut("p")
                .hidden()
                .accessibilityHidden(true)
        }
        .sheet(isPresented: $showsLauncher) {
            LauncherView(open: { open($0, detail: $1) }) { addsTransaction = true }
        }
        .sheet(isPresented: $addsTransaction) {
            NavigationStack {
                ActivityFormView(existing: nil) { app.noteLocalChange() }
            }
        }
        .onChange(of: addons.appRouteRequest) { _, route in
            guard let route else { return }
            addons.appRouteRequest = nil
            open(appRoute: route)
        }
    }

    private func open(_ destination: DesktopDestination, detail: DesktopDetail? = nil) {
        place = Place(destination: destination, detail: detail)
    }

    /// An add-on linking to one of the app's screens (`ctx.api.navigation`):
    /// the screens this app has open; others stay where they are.
    private func open(appRoute route: String) {
        let path = route.split(separator: "?").first.map(String.init) ?? route
        switch path.split(separator: "/").first.map(String.init) ?? "dashboard" {
        case "dashboard": open(.tab(.dashboard))
        case "insights", "performance", "income": open(.tab(.insights))
        case "holdings": open(.tab(.holdings))
        case "activities": open(.tab(.activities))
        case "goals": open(.page(.goals))
        case "settings": open(.page(.settings))
        default: break
        }
    }
}

/// A destination's screens, starting on `detail` when there is one.
private struct PageStack: View {
    let root: DesktopDestination
    @State private var path: [DesktopDetail]

    init(root: DesktopDestination, detail: DesktopDetail?) {
        self.root = root
        _path = State(initialValue: detail.map { [$0] } ?? [])
    }

    var body: some View {
        NavigationStack(path: $path) {
            root.screen
                .navigationDestination(for: DesktopDetail.self) { $0.screen }
        }
    }
}

private struct NavigationRail: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(AddonHost.self) private var addons
    @Binding var selection: DesktopDestination
    let search: () -> Void
    @AppStorage("desktop.sidebarExpanded") private var isExpanded = false
    @AppStorage(AddonPins.storageKey) private var pins = AddonPins()

    var body: some View {
        VStack(spacing: 0) {
            SidebarLogo(isExpanded: isExpanded) { selection = .tab(.dashboard) }
                .padding(.bottom, 24)
            SidebarSearchButton(isExpanded: isExpanded, action: search)
                .padding(.bottom, 16)

            ScrollView {
                VStack(spacing: 4) {
                    ForEach(DesktopDestination.builtIn, id: \.self) { item(for: $0) }
                    ForEach(addons.pages.filter(pins.contains)) { page in
                        SidebarItem(
                            destination: .page(.addon(page)), isExpanded: isExpanded, selection: $selection,
                            unpin: { pins.set(page, pinned: false) }
                        )
                    }
                    let others = addons.pages.filter { !pins.contains($0) }
                    if !others.isEmpty {
                        SidebarAddonsButton(
                            pages: others, isExpanded: isExpanded, selection: $selection,
                            pin: { pins.set($0, pinned: true) }
                        )
                    }
                }
            }
            .scrollIndicators(.never)
            .scrollBounceBehavior(.basedOnSize)

            VStack(spacing: 4) {
                item(for: .page(.connect))
                item(for: .page(.settings))
            }
            .padding(.top, 8)
            .padding(.bottom, 4)
            Rectangle().fill(Theme.border).frame(height: 1)
            toggle
            ProfileMenuButton(isExpanded: isExpanded)
                .padding(.top, 4)
        }
        .padding(.horizontal, 8)
        // Below the window controls or status bar whether or not the page has
        // a toolbar, so the rail keeps its place from page to page.
        .padding(.top, 56)
        .padding(.bottom, 8)
        .frame(width: isExpanded ? 220 : 70)
        .frame(maxHeight: .infinity)
        .clipped()
        .ignoresSafeArea(.container, edges: .top)
        .onChange(of: addons.pages, initial: true) { _, pages in pins.pinOnlyPage(of: pages) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L10n.t("common:layout.sidebar"))
    }

    private func item(for destination: DesktopDestination) -> some View {
        SidebarItem(destination: destination, isExpanded: isExpanded, selection: $selection)
    }

    private var toggle: some View {
        let name = L10n.t(isExpanded ? "common:layout.collapse_sidebar" : "common:layout.expand_sidebar")
        return Button {
            withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.3)) { isExpanded.toggle() }
        } label: {
            PhIcon("ph-sidebar", size: 20)
                .rotationEffect(.degrees(isExpanded ? 180 : 0))
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.5), value: isExpanded)
                .foregroundStyle(Theme.mutedForeground)
                .frame(width: 52, height: 40)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(maxWidth: .infinity, alignment: .trailing)
        .help(L10n.t("common:layout.toggle_sidebar"))
        .accessibilityLabel(name)
    }
}
