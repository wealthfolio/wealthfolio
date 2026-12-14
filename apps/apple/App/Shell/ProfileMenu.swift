import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The open profile's picture at the foot of the sidebar, and its menu
/// (`profile-menu.tsx`).
struct ProfileMenuButton: View {
    @Environment(AppModel.self) private var app
    let isExpanded: Bool
    @State private var isOpen = false
    @State private var isHovered = false
    @State private var editor: ProfileEditorView.Mode?

    var body: some View {
        if let profile = app.profile {
            Button {
                isOpen = true
            } label: {
                HStack(spacing: 12) {
                    ProfileAvatar(id: profile.avatarId, size: 24)
                        .rimmed(2, castsShadow: false)
                        .shadow(color: isHovered ? Theme.avatarGlow : .clear, radius: 5)
                    if isExpanded {
                        Text(verbatim: profile.name)
                            .font(Theme.textSM.weight(.medium))
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .transition(.sidebarLabel)
                        PhIcon("ph-caret-up-down", size: 16)
                            .foregroundStyle(Theme.mutedForeground)
                            .transition(.sidebarLabel)
                    }
                }
                .foregroundStyle(Theme.foreground)
                .padding(.leading, isExpanded ? 9 : 0)
                .padding(.trailing, isExpanded ? 8 : 0)
                .frame(maxWidth: .infinity)
                .frame(height: 48)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { hovered in withAnimation(.easeInOut(duration: 0.15)) { isHovered = hovered } }
            .help(profile.name)
            .accessibilityLabel(L10n.t("common:profiles.menuLabel", profile.name))
            .popover(isPresented: $isOpen, arrowEdge: isExpanded ? .top : .trailing) { menu(profile) }
            .sheet(item: $editor) { ProfileEditorView(mode: $0) }
        }
    }

    private func menu(_ profile: ProfileInfo) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                ProfileAvatar(id: profile.avatarId, size: 40)
                Text(verbatim: profile.name)
                    .font(Theme.textSM.weight(.medium))
                    .lineLimit(1)
            }
            .padding(12)
            separator
            row(L10n.t("common:profiles.settings"), icon: "ph-user") { editor = .edit(profile) }
            if app.profileCount > 1 {
                row(L10n.t("common:profiles.switch"), icon: "ph-users") { Task { await app.switchProfile() } }
            } else {
                row(L10n.t("common:profiles.add"), icon: "ph-plus-outline") { editor = .add }
            }
            if profile.lockEnabled {
                separator
                row(L10n.t("common:profiles.lock"), icon: "ph-lock-outline") { Task { await app.lock() } }
            }
        }
        .foregroundStyle(Theme.foreground)
        .padding(6)
        // As wide as the button it opens over.
        .frame(width: isExpanded ? 204 : 256)
        .presentationBackground(Theme.card)
    }

    private var separator: some View {
        Rectangle().fill(Theme.border).frame(height: 1).padding(.vertical, 4)
    }

    private func row(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button {
            isOpen = false
            action()
        } label: {
            HStack(spacing: 12) {
                PhIcon(icon, size: 16)
                Text(verbatim: title).font(Theme.textSM)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: 44)
        }
        .buttonStyle(SidebarButtonStyle())
    }
}

/// A profile's name and picture. Passwords, recovery codes and deleting a
/// profile are still in the desktop app.
struct ProfileEditorView: View {
    enum Mode: Identifiable {
        case add
        case edit(ProfileInfo)

        var id: String {
            switch self {
            case .add: "add"
            case .edit(let profile): profile.id
            }
        }
    }

    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    /// A window behind another one draws the main button without its colour.
    @Environment(\.appearsActive) private var appearsActive
    let mode: Mode
    @State private var name: String
    @State private var avatarId: String
    @State private var style: String?
    @State private var isSaving = false
    @State private var message: String?

    init(mode: Mode) {
        self.mode = mode
        switch mode {
        case .add:
            _name = State(initialValue: "")
            _avatarId = State(initialValue: Avatar.defaultId)
        case .edit(let profile):
            _name = State(initialValue: profile.name)
            _avatarId = State(initialValue: profile.avatarId)
        }
    }

    private var isAdding: Bool {
        if case .add = mode { true } else { false }
    }

    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(spacing: 20) {
            Text(L10n.t(isAdding ? "common:profiles.createTitle" : "common:profiles.yourProfile"))
                .font(Theme.textXL.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            ProfileAvatar(id: avatarId, size: 88).rimmed(7)
            TextField(L10n.t("common:profiles.name"), text: $name)
                .textFieldStyle(.roundedBorder)
                .controlSize(.large)
                .frame(maxWidth: 320)
                .onSubmit(save)
            avatarPicker
            if let message {
                Text(message).font(Theme.textSM).foregroundStyle(Theme.destructive)
            }
            Text(L10n.t("native:profile_passwords_elsewhere"))
                .font(Theme.textXS)
                .foregroundStyle(Theme.mutedForeground)
                .multilineTextAlignment(.center)
            HStack(spacing: 12) {
                Button(L10n.t("common:profiles.cancel"), role: .cancel) { dismiss() }
                    .buttonStyle(.glass)
                    .keyboardShortcut(.cancelAction)
                Button(L10n.t(isAdding ? "common:profiles.create" : "common:profiles.saveChanges"), action: save)
                    .buttonStyle(.glassProminent)
                    .tint(Theme.primary)
                    .foregroundStyle(appearsActive ? Theme.primaryForeground : Theme.mutedForeground)
                    .keyboardShortcut(.defaultAction)
                    .disabled(trimmedName.isEmpty || isSaving)
            }
            .controlSize(.large)
        }
        .foregroundStyle(Theme.foreground)
        .padding(24)
        .frame(idealWidth: 560, maxWidth: 560)
        .presentationBackground(Theme.card)
        .presentationSizing(.fitted)
        .interactiveDismissDisabled(isSaving)
    }

    private var avatarPicker: some View {
        VStack(spacing: 12) {
            WrappingRow(spacing: 4, lineSpacing: 4) {
                styleChip(nil)
                ForEach(Avatar.groups) { styleChip($0.name) }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(L10n.t("common:profiles.avatarStyle"))
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 62), spacing: 8)], spacing: 8) {
                    ForEach(Avatar.groups.filter { style == nil || style == $0.name }) { group in
                        ForEach(Array(group.avatars.enumerated()), id: \.element.id) { index, avatar in
                            choice(avatar, label: L10n.t(
                                "common:profiles.avatarLabel", Self.styleName(group.name), "\(index + 1)"
                            ))
                        }
                    }
                }
                .padding(6)
            }
            .frame(height: 210)
        }
    }

    private func choice(_ avatar: Avatar, label: String) -> some View {
        let selected = avatar.id == avatarId
        return Button {
            avatarId = avatar.id
        } label: {
            // Forty moving faces at once would be too much, here and to draw.
            ProfileAvatar(id: avatar.id, size: 56, animated: selected)
                .rimmed(3)
                .shadow(color: selected ? Theme.avatarGlow : .clear, radius: 5)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func styleChip(_ name: String?) -> some View {
        let selected = name == style
        return Button {
            style = name
        } label: {
            Text(Self.styleName(name ?? "avatarAll"))
                .font(Theme.textXS)
                .foregroundStyle(selected ? Theme.primaryForeground : Theme.mutedForeground)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(Capsule().fill(selected ? Theme.primary : .clear))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private static func styleName(_ key: String) -> String {
        L10n.t("common:profiles.\(key)")
    }

    private func save() {
        guard !trimmedName.isEmpty, !isSaving else { return }
        isSaving = true
        message = nil
        Task {
            do {
                if isAdding {
                    try await app.addProfile(name: trimmedName, avatarId: avatarId)
                } else {
                    try await app.updateProfile(name: trimmedName, avatarId: avatarId)
                }
                dismiss()
            } catch {
                message = displayMessage(for: error)
                isSaving = false
            }
        }
    }
}
