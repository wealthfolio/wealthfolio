import SwiftUI
import WealthfolioKit

/// The desktop add-on permission dialog (`addon-permission-dialog.tsx`): what
/// an add-on can read and change, how much, and which web hosts it may reach.
/// Shown before every install, and from an installed add-on's menu, where only
/// the network hosts can change.
struct AddonPermissionSheet: View {
    enum Mode {
        case install
        case review
    }

    let manifest: AddonManifest
    let mode: Mode
    let onApprove: ([String]) -> Void
    let onDeny: () -> Void

    @State private var approvedHosts: Set<String>
    @Environment(\.dismiss) private var dismiss

    init(manifest: AddonManifest, mode: Mode, onApprove: @escaping ([String]) -> Void, onDeny: @escaping () -> Void = {}) {
        self.manifest = manifest
        self.mode = mode
        self.onApprove = onApprove
        self.onDeny = onDeny
        _approvedHosts = State(initialValue: Set(manifest.approvedNetworkHosts))
    }

    private var functionCount: Int {
        manifest.consentPermissions.reduce(0) { $0 + $1.functions.count }
    }

    var body: some View {
        NavigationStack {
            List {
                Group {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(verbatim: manifest.name).font(Theme.textXL.weight(.semibold))
                            HStack(spacing: 8) {
                                Text(verbatim: "v\(manifest.version)")
                                if let author = manifest.author, !author.isEmpty {
                                    Text(verbatim: L10n.t("settings:addon_card_by", author))
                                }
                            }
                            .font(Theme.textNote)
                            .foregroundStyle(Theme.mutedForeground)
                            if let description = manifest.description, !description.isEmpty {
                                Text(verbatim: description).font(Theme.textCallout)
                            }
                        }
                        .padding(.vertical, 4)
                    }

                    Section {
                        Label(accessSummary, ph: functionCount > 8 ? "ph-warning" : "ph-info")
                            .foregroundStyle(functionCount > 8 ? Theme.destructive : functionCount > 3 ? Theme.warning : Theme.foreground)
                    }

                    Section {
                        if manifest.consentPermissions.isEmpty {
                            Text(L10n.t("settings:addon_permission_none_detected"))
                                .foregroundStyle(Theme.mutedForeground)
                        }
                        ForEach(manifest.consentPermissions, id: \.category) { permission in
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: Self.categoryName(permission.category)).font(Theme.textBase.weight(.medium))
                                Text(verbatim: Self.categoryDescription(permission))
                                    .font(Theme.textNote)
                                    .foregroundStyle(Theme.mutedForeground)
                                ForEach(permission.functions, id: \.name) { function in
                                    Label(
                                        Self.functionName(category: permission.category, name: function.name),
                                        ph: function.isDetected && !function.isDeclared ? "ph-warning" : "ph-check",
                                        size: 13
                                    )
                                    .font(Theme.textNote)
                                    .foregroundStyle(function.isDetected && !function.isDeclared ? Theme.warning : Theme.foreground)
                                }
                            }
                            .padding(.vertical, 2)
                        }
                    } header: {
                        ListSectionTitle(L10n.t("settings:addon_permission_list_title"))
                    }

                    if !manifest.networkHosts.isEmpty {
                        Section {
                            ForEach(manifest.networkHosts, id: \.self) { host in
                                Toggle(isOn: binding(for: host)) {
                                    VStack(alignment: .leading) {
                                        Text(verbatim: host).font(Theme.textBase.monospaced())
                                        Text(approvedHosts.contains(host)
                                            ? L10n.t("settings:addon_permission_approved")
                                            : L10n.t("settings:addon_permission_denied"))
                                            .font(Theme.textXS)
                                            .foregroundStyle(Theme.mutedForeground)
                                    }
                                }
                            }
                        } header: {
                            ListSectionTitle(L10n.t("settings:addon_permission_network_hosts"))
                        }
                    }
                }
                .themeRows()
            }
            .navigationTitle(L10n.t("settings:addon_permission_list_title"))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .safeAreaInset(edge: .bottom) { actions }
        }
    }

    @ViewBuilder
    private var actions: some View {
        VStack(spacing: 10) {
            switch mode {
            case .install:
                Button(L10n.t("settings:addon_permission_approve")) { approve() }
                    .buttonStyle(.borderedProminent)
                Button(L10n.t("settings:addon_permission_deny"), role: .cancel) {
                    onDeny()
                    dismiss()
                }
            case .review:
                if manifest.networkHosts.isEmpty {
                    Button(L10n.t("common:close")) { dismiss() }
                        .buttonStyle(.borderedProminent)
                } else {
                    Button(L10n.t("common:save")) { approve() }
                        .buttonStyle(.borderedProminent)
                    Button(L10n.t("common:close"), role: .cancel) { dismiss() }
                }
            }
        }
        .controlSize(.large)
        .frame(maxWidth: .infinity)
        .padding()
        .background(.bar)
    }

    private func approve() {
        onApprove(manifest.networkHosts.filter(approvedHosts.contains))
        dismiss()
    }

    private func binding(for host: String) -> Binding<Bool> {
        Binding(
            get: { approvedHosts.contains(host) },
            set: { isOn in
                if isOn { approvedHosts.insert(host) } else { approvedHosts.remove(host) }
            }
        )
    }

    private var accessSummary: String {
        if functionCount <= 3 { return L10n.t("settings:addon_permission_minimal") }
        if functionCount <= 8 { return L10n.t("settings:addon_permission_moderate") }
        return L10n.t("settings:addon_permission_extensive")
    }

    // The desktop's names for categories and functions, with the same fallbacks.

    private static func localized(_ key: String) -> String? {
        let value = L10n.t(key)
        return value == key ? nil : value
    }

    static func categoryName(_ category: String) -> String {
        localized("settings:addonPermissions.categories.\(category).name")
            ?? category.prefix(1).uppercased() + category.dropFirst()
    }

    static func categoryDescription(_ permission: AddonPermission) -> String {
        localized("settings:addonPermissions.categories.\(permission.category).description") ?? permission.purpose
    }

    static func functionName(category: String, name: String) -> String {
        let displayCategory = switch category {
        case "market-data": "market"
        case "contribution-limits": "contributionLimits"
        default: category
        }
        return localized("settings:addonPermissions.functions.\(displayCategory)_\(name)") ?? name
    }
}
