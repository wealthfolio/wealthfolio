import SwiftUI
import WealthfolioBridge
import WealthfolioKit
#if os(macOS)
import AppKit
#endif

/// Finds a page, an action, a holding or an account by name
/// (`app-launcher.tsx`). Opens with ⌘K, ⌘P or the sidebar's search.
struct LauncherView: View {
    @Environment(AppModel.self) private var app
    @Environment(AddonHost.self) private var addons
    @Environment(\.dismiss) private var dismiss
    let open: (DesktopDestination, DesktopDetail?) -> Void
    let addTransaction: () -> Void
    @State private var model = LauncherModel()
    @FocusState private var isSearching: Bool

    var body: some View {
        VStack(spacing: 0) {
            searchField
            Hairline()
            results
        }
        .foregroundStyle(Theme.foreground)
        .frame(idealWidth: 720, maxWidth: 720)
        .background(Theme.card)
        .presentationBackground(Theme.card)
        .presentationSizing(.fitted)
        .presentationCornerRadius(28)
        .onAppear {
            model.show(actions: actions)
            isSearching = true
        }
        .task {
            guard let core = app.core else { return }
            await model.load(core: core, accountIcon: Self.accountIcon)
        }
        #if os(macOS)
        .background(ClickAway { dismiss() })
        #endif
        .background {
            // The shortcut that opened it closes it.
            ForEach(["k", "p"], id: \.self) { key in
                Button(L10n.t("common:component.close")) { dismiss() }
                    .keyboardShortcut(KeyEquivalent(Character(key)))
            }
            .hidden()
            .accessibilityHidden(true)
        }
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            PhIcon("ph-magnifying-glass", size: 20)
                .foregroundStyle(Theme.foreground.opacity(0.5))
                .accessibilityHidden(true)
            TextField(L10n.t("common:component.search_actions_holdings_accounts"), text: $model.query)
                .textFieldStyle(.plain)
                .font(Theme.textBase)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .focused($isSearching)
                .onSubmit { if let item = model.selected { run(item) } }
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
            Button {
                dismiss()
            } label: {
                PhIcon("ph-x", size: 14)
                    .foregroundStyle(Theme.mutedForeground)
                    .frame(width: 32, height: 32)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel(L10n.t("common:component.close"))
        }
        .padding(.leading, 20)
        .padding(.trailing, 16)
        .frame(height: 64)
    }

    private var results: some View {
        let sections = model.sections
        return ScrollViewReader { scroll in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(sections, id: \.section) { section, items in
                        Text(Self.title(section))
                            .font(Theme.textXS.weight(.medium))
                            .foregroundStyle(Theme.mutedForeground)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 8)
                            .padding(.top, section == sections.first?.section ? 0 : 4)
                            .accessibilityAddTraits(.isHeader)
                        ForEach(items) { row($0) }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
            }
            .overlay {
                if sections.isEmpty {
                    Text(L10n.t("common:component.no_matches_found"))
                        .font(Theme.textSM)
                        .frame(maxHeight: .infinity, alignment: .top)
                        .padding(.top, 24)
                }
            }
            .onChange(of: model.selectedId) { _, id in
                // The first row with its heading, others as little as needed.
                if let id { scroll.scrollTo(id, anchor: id == sections.first?.items.first?.id ? .bottom : nil) }
            }
        }
        .frame(height: 420)
    }

    private func row(_ item: LauncherItem) -> some View {
        let selected = item.id == model.selectedId
        let shape = RoundedRectangle(cornerRadius: 20, style: .continuous)
        return Button {
            run(item)
        } label: {
            HStack(spacing: 10) {
                PhIcon(item.icon, size: 20).foregroundStyle(Theme.mutedForeground)
                HStack(spacing: 10) {
                    Text(verbatim: item.title).fontWeight(.medium)
                    if let detail = item.detail {
                        Text(verbatim: detail).foregroundStyle(Theme.mutedForeground)
                    }
                }
                .lineLimit(1)
                Spacer(minLength: 0)
            }
            .font(Theme.textSM)
            .padding(.horizontal, 8)
            .frame(minHeight: 44)
            .background(shape.fill(selected ? Theme.accent : .clear))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .id(item.id)
        .onHover { if $0 { model.select(item) } }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func move(_ step: Int) -> KeyPress.Result {
        model.moveSelection(by: step)
        return .handled
    }

    private static func title(_ section: LauncherItem.Section) -> String {
        switch section {
        case .recent: L10n.t("common:component.recent")
        case .add: L10n.t("common:add")
        case .navigation: L10n.t("common:component.launcher_navigation")
        case .appearance: L10n.t("common:component.launcher_appearance")
        case .tools: L10n.t("common:component.launcher_tools")
        case .holdings: L10n.t("common:component.holdings")
        case .accounts: L10n.t("common:component.accounts")
        }
    }

    private static func accountIcon(_ type: String) -> String {
        switch type {
        case "SECURITIES": "category-Briefcase"
        case "CASH": "category-DollarSign"
        case "CREDIT_CARD": "category-CreditCard"
        case "CRYPTOCURRENCY": "ph-bitcoin"
        default: "ph-wallet"
        }
    }

    // MARK: Actions

    /// What this app can do of the web's list; the rest joins with its screen.
    private var actions: [LauncherItem] {
        let pages: [(DesktopDestination, String?, [String])] = [
            (.tab(.dashboard), "common:nav.label_dashboard", ["home", "overview", "summary"]),
            (.tab(.insights), "common:nav.label_insights", ["insights", "analytics"]),
            (.tab(.holdings), "common:nav.label_holdings", ["holdings", "portfolio", "assets", "positions", "stocks"]),
            (.tab(.activities), "common:nav.label_activities", ["transactions", "trades", "history"]),
            (.page(.goals), "common:nav.label_goals", ["goals", "fire", "retire", "retirement", "savings", "planner"]),
            (.page(.assistant), "common:nav.label_assistant", ["ai", "assistant", "chat", "help", "ask"]),
            (.page(.settings), nil, ["preferences", "config", "configuration"]),
        ]
        let hidden = app.hidesAmounts
        return [
            LauncherItem(
                "add-transaction", .add, title: L10n.t("common:component.add_transaction"),
                keywords: [
                    "add", "new", "create", "transaction", "activity", "any", "record", "buy", "purchase", "sell", "sale",
                    "dividend", "deposit", "withdrawal", "interest",
                ],
                icon: "ph-activities"
            ),
        ] + pages.map { page, label, keywords in
            LauncherItem(
                Self.id(page), .navigation, title: label.map { L10n.t($0) } ?? page.title, keywords: keywords,
                icon: page.image
            )
        } + addons.pages.map { page in
            LauncherItem(Self.id(.page(.addon(page))), .navigation, title: page.title, icon: "ph-addons")
        } + [
            LauncherItem(
                "privacy", .appearance,
                title: L10n.t(hidden ? "common:component.show_balance" : "common:component.hide_balance"),
                keywords: ["privacy", "hide", "show", "balance", "toggle", "visibility"],
                icon: hidden ? "ph-eye" : "ph-eye-slash"
            ),
            LauncherItem(
                "theme:light", .appearance, title: L10n.t("common:component.theme_light"),
                keywords: ["theme", "light", "appearance", "mode"], icon: "ph-sun"
            ),
            LauncherItem(
                "theme:dark", .appearance, title: L10n.t("common:component.theme_dark"),
                keywords: ["theme", "dark", "appearance", "mode"], icon: "ph-moon"
            ),
            LauncherItem(
                "theme:system", .appearance, title: L10n.t("common:component.theme_system"),
                keywords: ["theme", "system", "appearance", "mode", "auto"], icon: "ph-monitor"
            ),
            LauncherItem(
                "update-prices", .tools, title: L10n.t("common:component.update_quotes_label"),
                keywords: ["update", "portfolio", "market data", "quotes", "refresh", "sync"], icon: "ph-refresh"
            ),
            LauncherItem(
                "rebuild-history", .tools, title: L10n.t("common:component.rebuild_full_history_label"),
                keywords: ["rebuild", "history", "recalculate", "portfolio", "backfill", "full"], icon: "ph-clock"
            ),
            LauncherItem(
                "manage-accounts", .tools, title: L10n.t("common:component.manage_accounts"),
                keywords: ["accounts", "manage", "edit", "settings"], icon: "category-CreditCard"
            ),
        ]
    }

    private static func id(_ destination: DesktopDestination) -> String {
        switch destination {
        case .tab(let tab): "page:\(tab)"
        case .page(let page): "page:\(page.id)"
        }
    }

    private func run(_ item: LauncherItem) {
        let id = item.source
        dismiss()
        switch id {
        case "privacy":
            app.hidesAmounts.toggle()
        case "theme:light", "theme:dark", "theme:system":
            let theme = String(id.dropFirst("theme:".count))
            Task { try? await app.updateSettings(SettingsPatch(theme: theme)) }
        case "update-prices":
            app.refreshInBackground()
        case "rebuild-history":
            Task { await app.rebuildHistory() }
        default:
            model.remember(item)
            go(to: id)
        }
    }

    private func go(to id: String) {
        if id == "add-transaction" {
            addTransaction()
        } else if id == "manage-accounts" {
            open(.page(.settings), .accounts)
        } else if id.hasPrefix("account:") {
            open(.tab(.dashboard), .account(String(id.dropFirst("account:".count))))
        } else if id.hasPrefix("holding:") {
            if let holding = model.holdings[String(id.dropFirst("holding:".count))] {
                open(.tab(.holdings), .holding(holding))
            }
        } else {
            let destinations = DesktopDestination.builtIn + [.page(.settings)] + addons.pages.map { .page(.addon($0)) }
            if let destination = destinations.first(where: { Self.id($0) == id }) { open(destination, nil) }
        }
    }
}

#if os(macOS)
/// Closes a sheet on a click in the window behind it, as the web's dialogs do.
/// A sheet on the Mac ignores those clicks.
private struct ClickAway: NSViewRepresentable {
    let action: () -> Void

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        context.coordinator.monitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { [weak view] event in
            guard let sheet = view?.window, let parent = sheet.sheetParent, event.window === parent else { return event }
            action()
            return nil
        }
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}

    static func dismantleNSView(_ view: NSView, coordinator: Coordinator) {
        coordinator.monitor.map(NSEvent.removeMonitor)
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator {
        var monitor: Any?
    }
}
#endif
