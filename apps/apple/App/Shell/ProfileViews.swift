import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The desktop app's profile chooser: shown when the data folder holds
/// several profiles.
struct ProfileChooserView: View {
    @Environment(AppModel.self) private var app
    let profiles: [ProfileInfo]

    var body: some View {
        VStack(spacing: 24) {
            Text(L10n.t("common:profiles.chooseProfile"))
                .font(Theme.text2XL.weight(.semibold))
            VStack(spacing: 8) {
                ForEach(profiles, id: \.id) { profile in
                    Button {
                        Task { await app.choose(profile) }
                    } label: {
                        HStack(spacing: 12) {
                            ProfileAvatar(id: profile.avatarId, size: 40).rimmed(3)
                            Text(profile.name)
                            Spacer()
                            if profile.lockEnabled {
                                Image("ph-lock")
                                    .foregroundStyle(Theme.mutedForeground)
                                    .accessibilityLabel(L10n.t("common:profiles.password"))
                            }
                        }
                        .padding(.horizontal, 16)
                        .frame(height: 64)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .background(Theme.secondary, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
            }
            .frame(maxWidth: 360)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Asks for a locked profile's password or recovery code, as the desktop
/// unlock screen does. The core checks it; nothing is stored here.
struct UnlockProfileView: View {
    @Environment(AppModel.self) private var app
    let profile: ProfileInfo
    let message: String?
    @State private var password = ""
    @State private var isUnlocking = false

    var body: some View {
        VStack(spacing: 16) {
            ProfileAvatar(id: profile.avatarId, size: 88).rimmed(7)
            Text(L10n.t("common:profiles.unlockLabel", profile.name))
                .font(Theme.text2XL.weight(.semibold))
            SecureField(L10n.t("common:profiles.enterPassword"), text: $password)
                .textContentType(.password)
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 320)
                .onSubmit(unlock)
            if let message {
                Text(message)
                    .font(Theme.textCallout)
                    .foregroundStyle(Theme.destructive)
            }
            Button(L10n.t("common:profiles.unlock"), action: unlock)
                .buttonStyle(.glassProminent)
                .foregroundStyle(Theme.primaryForeground)
                .disabled(password.isEmpty || isUnlocking)
            Button(L10n.t("common:profiles.backToProfiles")) {
                Task { await app.showProfiles() }
            }
            .buttonStyle(.plain)
            .foregroundStyle(Theme.mutedForeground)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func unlock() {
        guard !password.isEmpty, !isUnlocking else { return }
        isUnlocking = true
        let entered = password
        password = ""
        Task {
            await app.start(profile: profile, password: entered)
            isUnlocking = false
        }
    }
}
