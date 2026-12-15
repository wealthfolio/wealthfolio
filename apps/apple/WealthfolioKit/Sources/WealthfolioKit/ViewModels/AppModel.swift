import Foundation
import Observation
import WealthfolioBridge

/// App-wide state: opening the core, first-run setup, settings, privacy mode
/// and the "data changed" signal screens reload on.
@MainActor
@Observable
public final class AppModel {
    public enum Phase: Equatable {
        case launching
        case failed(String)
        /// Several profiles and none chosen yet, as the desktop chooser.
        case chooseProfile([ProfileInfo])
        /// A locked profile needs its password; `message` explains a failed try.
        case unlock(ProfileInfo, message: String?)
        case onboarding
        case ready
    }

    public private(set) var phase: Phase = .launching
    public private(set) var settings: AppSettings?
    /// The open profile, and how many the data folder holds.
    public private(set) var profile: ProfileInfo?
    public private(set) var profileCount = 0
    /// Incremented whenever stored valuations change; screens use it as their
    /// `.task(id:)` so they reload after a recalculation.
    public private(set) var dataVersion = 0
    public private(set) var isUpdating = false
    public private(set) var lastSyncFailed = false

    /// Hides amounts. Kept per device, like the web app's `privacy-settings`
    /// browser setting; never synced, not a secret.
    public var hidesAmounts: Bool {
        didSet { defaults.set(hidesAmounts, forKey: Self.privacyKey) }
    }

    public private(set) var session: CoreSession?
    public var core: (any WealthfolioCoreProtocol)? { session?.core }

    /// Sees every core event after the app has; the add-on host forwards
    /// them to add-ons as the desktop app's window events.
    @ObservationIgnored public var onCoreEvent: ((CoreEvent) -> Void)?

    /// Opens a profile's database; tests pass their own.
    public typealias Opener = @Sendable (_ profileId: String?, _ password: String?) async throws -> CoreSession

    private static let privacyKey = "privacy.hidesAmounts"
    private let defaults: UserDefaults
    private let open: Opener
    private var eventTask: Task<Void, Never>?
    /// An open is under way: each window asks for one as it appears.
    private var isOpening = false

    public init(
        defaults: UserDefaults = .standard,
        open: @escaping Opener = { try await CoreSession.open(profileId: $0, password: $1) }
    ) {
        self.defaults = defaults
        self.open = open
        self.hidesAmounts = defaults.bool(forKey: Self.privacyKey)
    }

    /// Whether the language the app is shown in reads right to left.
    private static let readsRightToLeft = Bundle.main.preferredLocalizations.first
        .map { Locale.Language(identifier: $0).characterDirection == .rightToLeft } ?? false

    public var formatter: ValueFormatter {
        ValueFormatter(
            locale: FormattingRegion.locale(for: settings?.formattingRegion),
            hidesAmounts: hidesAmounts,
            isolatesFigures: Self.readsRightToLeft
        )
    }

    public var baseCurrency: String { settings?.baseCurrency ?? "USD" }

    /// Opens the core, then decides between first-run setup and the app.
    /// Without a profile it opens the only one, as desktop startup does.
    ///
    /// The session is kept only once the profile and its settings are read.
    /// When one of those reads fails the database is closed again, so Retry
    /// starts from nothing instead of finding a half-open profile.
    public func start(profile: ProfileInfo? = nil, password: String? = nil) async {
        guard session == nil, !isOpening else { return }
        isOpening = true
        defer { isOpening = false }
        phase = .launching
        var opened: CoreSession?
        do {
            let session = try await open(profile?.id, password)
            opened = session
            let openProfile = try session.core.profile()
            let count = Int(try session.core.profileCount())
            let settings = try await session.core.getSettings()
            self.session = session
            listen(to: session.events)
            self.profile = openProfile
            profileCount = count
            self.settings = settings
            phase = settings.onboardingCompleted ? .ready : .onboarding
            if settings.onboardingCompleted {
                refreshInBackground()
            }
        } catch {
            if let opened {
                await Task.detached(priority: .userInitiated) { opened.releaseForExit() }.value
            }
            if case BridgeError.Profile(let code, let message) = error {
                await showProfileStep(code: code, message: message, profile: profile)
            } else {
                phase = .failed(displayMessage(for: error))
            }
        }
    }

    /// Closes the open profile's database as the app terminates. Blocking.
    public func releaseForExit() {
        session?.releaseForExit()
    }

    /// Opens the chosen profile, asking for its password first when it has one.
    public func choose(_ profile: ProfileInfo) async {
        if profile.lockEnabled {
            phase = .unlock(profile, message: nil)
        } else {
            await start(profile: profile)
        }
    }

    /// Closes the open profile and shows the others, as the web's menu does.
    public func switchProfile() async {
        await closeProfile()
        await showProfiles()
    }

    /// Closes the open profile and asks for its password again.
    public func lock() async {
        guard let profile, profile.lockEnabled else { return }
        await closeProfile()
        phase = .unlock(profile, message: nil)
    }

    public func updateProfile(name: String, avatarId: String) async throws {
        guard let core else { return }
        profile = try await Task.detached { try core.updateProfile(name: name, avatarId: avatarId) }.value
    }

    /// Adds a profile and opens it in place of this one.
    public func addProfile(name: String, avatarId: String) async throws {
        guard let core else { return }
        let added = try await Task.detached { try core.createProfile(name: name, avatarId: avatarId) }.value
        await closeProfile()
        await start(profile: added)
    }

    /// Closes the open profile's database, so another can open. The theme
    /// stays until the next profile's settings are read.
    private func closeProfile() async {
        guard let session else { return }
        phase = .launching
        eventTask?.cancel()
        self.session = nil
        profile = nil
        isUpdating = false
        await Task.detached(priority: .userInitiated) { session.releaseForExit() }.value
    }

    public func showProfiles() async {
        await showProfileStep(code: "PROFILE_CHOICE_REQUIRED", message: "", profile: nil)
    }

    private func showProfileStep(code: String, message: String, profile: ProfileInfo?) async {
        let profiles: [ProfileInfo]
        do {
            profiles = try await availableProfiles()
        } catch {
            phase = .failed(displayMessage(for: error))
            return
        }
        switch code {
        case "PROFILE_CHOICE_REQUIRED":
            phase = .chooseProfile(profiles)
        case "PROFILE_LOCKED", "PROFILE_PASSWORD_INVALID", "PROFILE_COOLDOWN":
            // The only profile was locked when none was named.
            guard let locked = profile ?? (profiles.count == 1 ? profiles.first : nil) else {
                phase = .chooseProfile(profiles)
                return
            }
            phase = .unlock(locked, message: code == "PROFILE_LOCKED" ? nil : message)
        default:
            phase = .failed(message)
        }
    }

    /// First-run setup: base currency and timezone, as the web onboarding saves.
    public func completeOnboarding(baseCurrency: String, timezone: String) async throws {
        guard let core else { return }
        settings = try await core.updateSettings(
            patch: SettingsPatch(
                baseCurrency: baseCurrency,
                timezone: timezone,
                onboardingCompleted: true
            )
        )
        phase = .ready
        refreshInBackground()
    }

    public func updateSettings(_ patch: SettingsPatch) async throws {
        guard let core else { return }
        settings = try await core.updateSettings(patch: patch)
    }

    /// Syncs prices and updates stale accounts (launch, foreground, pull to refresh).
    public func refresh() async {
        guard let core else { return }
        _ = try? await core.refreshPortfolio(syncMarketData: true, forceFull: false)
    }

    /// Works the whole valuation history out again, after a price sync.
    public func rebuildHistory() async {
        guard let core else { return }
        _ = try? await core.refreshPortfolio(syncMarketData: true, forceFull: true)
    }

    public func refreshInBackground() {
        Task { await refresh() }
    }

    private func listen(to events: AsyncStream<CoreEvent>) {
        eventTask?.cancel()
        eventTask = Task { [weak self] in
            for await event in events {
                self?.handle(event)
            }
        }
    }

    private func handle(_ event: CoreEvent) {
        defer { onCoreEvent?(event) }
        switch event {
        case .marketSyncStarted, .portfolioUpdateStarted:
            isUpdating = true
        case .marketSyncCompleted(let failedAssetCount):
            lastSyncFailed = failedAssetCount > 0
        case .marketSyncFailed:
            lastSyncFailed = true
        case .portfolioUpdateFailed:
            isUpdating = false
            dataVersion += 1
        case .portfolioUpdateCompleted:
            isUpdating = false
            dataVersion += 1
        }
    }

    /// Screens call this after their own writes so others reload too.
    public func noteLocalChange() {
        dataVersion += 1
    }
}
