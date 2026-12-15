import SwiftUI
import UniformTypeIdentifiers
import WealthfolioBridge
import WealthfolioKit

/// Settings → Add-ons: the desktop add-on screen. Installed add-ons with their
/// switches and menus, the add-on store, and install from a ZIP file. Every
/// install shows the permission sheet first; every change restarts add-ons.
struct AddonsView: View {
    enum Tab: Hashable { case installed, available }

    @Environment(AppModel.self) private var app
    @Environment(AddonHost.self) private var host
    @State private var model = AddonsModel()
    @State private var tab: Tab = .installed
    @State private var pending: PendingInstall?
    @State private var reviewing: InstalledAddon?
    @State private var removing: InstalledAddon?
    @State private var importing = false
    @State private var busyId: String?
    @State private var errorMessage: String?

    /// An add-on waiting on the permission sheet.
    struct PendingInstall: Identifiable {
        enum Source { case store, file(Data) }
        let manifest: AddonManifest
        let source: Source
        var id: String { manifest.id }
    }

    var body: some View {
        List {
            Group {
                Section {
                    Picker(selection: $tab) {
                        Text(L10n.t("settings:addons_tab_installed")).tag(Tab.installed)
                        Text(L10n.t("settings:addons_tab_available")).tag(Tab.available)
                    } label: { EmptyView() }
                        .pickerStyle(.segmented)
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets())
                }
                if let errorMessage {
                    Section { Text(verbatim: errorMessage).foregroundStyle(Theme.destructive) }
                }
                switch tab {
                case .installed: installedSection
                case .available: storeSection
                }
                Section {
                    Text(L10n.t("settings:addons_security_message"))
                        .font(Theme.textNote)
                        .foregroundStyle(Theme.mutedForeground)
                }
            }
            .themeRows()
        }
        .themePage()
        .navigationTitle(L10n.t("settings:addons"))
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Button { importing = true } label: {
                        Label(L10n.t("settings:addons_install_from_file"), ph: "ph-tray")
                    }
                    Button { Task { await checkUpdates() } } label: {
                        Label(L10n.t("settings:addons_check_updates"), ph: "ph-arrows-clockwise")
                    }
                } label: {
                    PhIcon("ph-dots-three-circle", size: 22)
                }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.zip]) { result in
            if case .success(let url) = result { Task { await inspect(file: url) } }
        }
        .sheet(item: $pending) { pending in
            AddonPermissionSheet(manifest: pending.manifest, mode: .install) { hosts in
                Task { await install(pending, approvedHosts: hosts) }
            } onDeny: {
                if case .store = pending.source, let core = app.core {
                    Task { await model.discardStaged(id: pending.manifest.id, core: core) }
                }
            }
        }
        .sheet(item: $reviewing) { addon in
            AddonPermissionSheet(manifest: addon.metadata, mode: .review) { hosts in
                perform(addon.id) { core in try await model.approveHosts(hosts, for: addon, core: core) }
            }
        }
        .confirmationDialog(
            L10n.t("settings:addons_remove_confirm_title"),
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { addon in
            Button(L10n.t("settings:addons_remove_addon"), role: .destructive) {
                perform(addon.id) { core in try await model.uninstall(addon, core: core) }
            }
        } message: { _ in
            Text(L10n.t("settings:addons_remove_confirm_description"))
        }
        .task {
            guard let core = app.core else { return }
            await model.loadInstalled(core: core)
            await model.checkUpdates(core: core)
        }
        .task(id: tab) {
            if tab == .available, model.store.value == nil, let core = app.core {
                await model.loadStore(core: core)
            }
        }
    }

    // MARK: Installed

    @ViewBuilder
    private var installedSection: some View {
        switch model.installed {
        case .idle, .loading:
            Section { ProgressView().frame(maxWidth: .infinity) }
        case .failed(let message):
            Section { Text(verbatim: message).foregroundStyle(Theme.destructive) }
        case .loaded(let addons) where addons.isEmpty:
            Section {
                ContentUnavailableView {
                    EmptyStateLabel(L10n.t("settings:addons_empty_title"), icon: "ph-addons")
                } description: {
                    Text(L10n.t("settings:addons_empty_description"))
                } actions: {
                    Button(L10n.t("settings:addons_browse_button")) { tab = .available }
                        .buttonStyle(.borderedProminent)
                }
            }
        case .loaded(let addons):
            Section {
                ForEach(addons) { addon in
                    installedRow(addon)
                }
            } header: {
                ListSectionTitle(L10n.plural("settings:addons_installed_count", count: addons.count))
            }
        }
    }

    private func installedRow(_ addon: InstalledAddon) -> some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(verbatim: addon.metadata.name).font(Theme.textBase.weight(.medium))
                    Text(verbatim: "v\(addon.metadata.version)")
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                }
                if let description = addon.metadata.description, !description.isEmpty {
                    Text(verbatim: description)
                        .font(Theme.textNote)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(2)
                }
                if let update = model.updates[addon.id], update.updateInfo.updateAvailable {
                    Button {
                        perform(addon.id) { core in try await model.update(addon, core: core) }
                    } label: {
                        Label(
                            "\(L10n.t("settings:addon_update_update_button")) \(update.updateInfo.latestVersion)",
                            ph: "ph-arrow-up", size: 13
                        )
                        .font(Theme.textNote.weight(.medium))
                    }
                    .buttonStyle(.borderless)
                    .tint(update.updateInfo.isCritical == true ? Theme.destructive : Theme.primary)
                }
            }
            Spacer(minLength: 8)
            if busyId == addon.id {
                ProgressView()
            } else {
                Toggle(isOn: Binding(
                    get: { addon.isEnabled },
                    set: { _ in perform(addon.id) { core in try await model.toggle(addon, core: core) } }
                )) { EmptyView() }
                    .labelsHidden()
            }
        }
        .contextMenu { rowMenu(addon) }
        .swipeActions {
            Button(role: .destructive) { removing = addon } label: {
                Label(L10n.t("settings:addons_remove_addon"), ph: "ph-trash")
            }
        }
    }

    @ViewBuilder
    private func rowMenu(_ addon: InstalledAddon) -> some View {
        Button { reviewing = addon } label: {
            Label(L10n.t("settings:addons_view_permissions"), ph: "ph-eye")
        }
        Button(role: .destructive) { removing = addon } label: {
            Label(L10n.t("settings:addons_remove_addon"), ph: "ph-trash")
        }
    }

    // MARK: Store

    @ViewBuilder
    private var storeSection: some View {
        switch model.store {
        case .idle, .loading:
            Section { ProgressView().frame(maxWidth: .infinity) }
        case .failed(let message):
            Section {
                ErrorStateView(message: message) {
                    Task { if let core = app.core { await model.loadStore(core: core) } }
                }
            }
        case .loaded(let listings):
            let installedIds = Set(model.installed.value?.map(\.id) ?? [])
            Section {
                if listings.isEmpty {
                    Text(L10n.t("settings:addon_store_no_addons")).foregroundStyle(Theme.mutedForeground)
                }
                ForEach(listings) { listing in
                    storeRow(listing, installed: installedIds.contains(listing.id))
                }
            }
        }
    }

    private func storeRow(_ listing: AddonStoreListing, installed: Bool) -> some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: listing.name).font(Theme.textBase.weight(.medium))
                Text(verbatim: L10n.t("settings:addon_card_by", listing.author))
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground)
                Text(verbatim: listing.description)
                    .font(Theme.textNote)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(3)
            }
            Spacer(minLength: 8)
            if busyId == listing.id {
                ProgressView()
            } else if installed {
                Text(L10n.t("settings:addon_card_installed"))
                    .font(Theme.textNote)
                    .foregroundStyle(Theme.mutedForeground)
            } else if listing.isInstallable {
                Button(L10n.t("settings:addon_card_install")) { Task { await stage(listing) } }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            } else {
                Text(listing.status == "coming-soon"
                    ? L10n.t("settings:addon_card_coming_soon")
                    : L10n.t("settings:addon_card_unavailable"))
                    .font(Theme.textNote)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    // MARK: Actions (the desktop's calls, in its order)

    private func stage(_ listing: AddonStoreListing) async {
        guard let core = app.core else { return }
        busyId = listing.id
        defer { busyId = nil }
        do {
            pending = PendingInstall(manifest: try await model.stage(storeId: listing.id, core: core), source: .store)
            errorMessage = nil
        } catch {
            errorMessage = displayMessage(for: error)
        }
    }

    private func inspect(file url: URL) async {
        guard let core = app.core else { return }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        do {
            let data = try Data(contentsOf: url)
            pending = PendingInstall(manifest: try await model.inspect(zip: data, core: core), source: .file(data))
            errorMessage = nil
        } catch {
            errorMessage = displayMessage(for: error)
        }
    }

    private func install(_ pending: PendingInstall, approvedHosts: [String]) async {
        perform(pending.manifest.id) { core in
            switch pending.source {
            case .store:
                try await model.installStaged(id: pending.manifest.id, approvedHosts: approvedHosts, core: core)
            case .file(let data):
                try await model.install(zip: data, approvedHosts: approvedHosts, core: core)
            }
        }
        tab = .installed
    }

    private func checkUpdates() async {
        guard let core = app.core else { return }
        await model.checkUpdates(core: core)
    }

    /// Runs one change, then reloads the list and restarts add-ons.
    private func perform(_ id: String, _ change: @escaping (any WealthfolioCoreProtocol) async throws -> Void) {
        guard let core = app.core else { return }
        Task {
            busyId = id
            defer { busyId = nil }
            do {
                try await change(core)
                errorMessage = nil
            } catch {
                errorMessage = displayMessage(for: error)
            }
            await model.loadInstalled(core: core)
            await host.reload()
        }
    }
}
