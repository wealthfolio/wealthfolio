import SwiftUI
import WealthfolioKit

/// A place the desktop sidebar opens: one of the tabs, or a page the phone
/// keeps under More.
enum DesktopDestination: Hashable {
    case tab(AppTab)
    case page(MoreDestination)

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

/// The desktop and iPad layout (`app-sidebar.tsx`): a narrow icon rail with the
/// logo on top, the main pages, add-on pages, then Connect and Settings at
/// the foot, and a toggle that widens it to show names.
struct DesktopShell: View {
    @Environment(AddonHost.self) private var addons
    @State private var selection: DesktopDestination = .tab(.dashboard)

    var body: some View {
        HStack(spacing: 0) {
            NavigationRail(
                primary: [
                    .tab(.dashboard), .tab(.insights), .tab(.holdings), .tab(.activities),
                    .page(.goals), .page(.assistant),
                ] + addons.pages.map { .page(.addon($0)) },
                secondary: [.page(.connect), .page(.settings)],
                selection: $selection
            )
            NavigationStack { selection.screen }
                .id(selection)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(PageBackground())
        #if os(macOS)
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        #endif
        .onChange(of: addons.appRouteRequest) { _, route in
            guard let route else { return }
            addons.appRouteRequest = nil
            open(appRoute: route)
        }
    }

    /// An add-on linking to one of the app's screens (`ctx.api.navigation`):
    /// the screens this app has open; others stay where they are.
    private func open(appRoute route: String) {
        let path = route.split(separator: "?").first.map(String.init) ?? route
        switch path.split(separator: "/").first.map(String.init) ?? "dashboard" {
        case "dashboard": selection = .tab(.dashboard)
        case "insights", "performance", "income": selection = .tab(.insights)
        case "holdings": selection = .tab(.holdings)
        case "activities": selection = .tab(.activities)
        case "goals": selection = .page(.goals)
        case "settings": selection = .page(.settings)
        default: break
        }
    }
}

private struct NavigationRail: View {
    let primary: [DesktopDestination]
    let secondary: [DesktopDestination]
    @Binding var selection: DesktopDestination
    @AppStorage("desktop.sidebarExpanded") private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Image("Logo")
                .resizable()
                .interpolation(.high)
                .frame(width: 40, height: 40)
                .clipShape(Circle())
                .frame(maxWidth: .infinity, alignment: expanded ? .leading : .center)
                .padding(.leading, expanded ? 8 : 0)
                .padding(.bottom, 20)
                .accessibilityHidden(true)

            ScrollView {
                VStack(spacing: 4) {
                    ForEach(primary, id: \.self) { item(for: $0) }
                }
            }
            .scrollIndicators(.never)

            ForEach(secondary, id: \.self) { item(for: $0) }
            Divider()
                .overlay(Theme.border)
                .padding(.vertical, 4)
            Button {
                withAnimation(.easeInOut(duration: 0.25)) { expanded.toggle() }
            } label: {
                PhIcon("ph-sidebar", size: 18)
                    .foregroundStyle(Theme.mutedForeground)
                    .frame(maxWidth: .infinity, alignment: expanded ? .trailing : .center)
                    .frame(height: 32)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(expanded ? L10n.t("common:layout.collapse_sidebar") : L10n.t("common:layout.expand_sidebar"))
            .accessibilityLabel(expanded ? L10n.t("common:layout.collapse_sidebar") : L10n.t("common:layout.expand_sidebar"))
        }
        .padding(.horizontal, 8)
        // Below the window controls or status bar whether or not the page has
        // a toolbar, so the rail keeps its place from page to page.
        .padding(.top, 56)
        .padding(.bottom, 12)
        .frame(width: expanded ? 220 : 70)
        .frame(maxHeight: .infinity)
        .ignoresSafeArea(.container, edges: .top)
    }

    private func item(for destination: DesktopDestination) -> some View {
        let selected = destination == selection
        return Button {
            selection = destination
        } label: {
            HStack(spacing: 10) {
                Image(destination.image)
                    .resizable()
                    .frame(width: 20, height: 20)
                if expanded {
                    Text(verbatim: destination.title)
                        .font(Theme.textSM.weight(.medium))
                        .lineLimit(1)
                        .transition(.opacity)
                }
            }
            .foregroundStyle(Theme.foreground)
            .frame(maxWidth: .infinity, alignment: expanded ? .leading : .center)
            .padding(.horizontal, expanded ? 12 : 0)
            .frame(height: 48)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(selected ? Theme.secondary : .clear)
            )
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .help(destination.title)
        .accessibilityLabel(Text(verbatim: destination.title))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
