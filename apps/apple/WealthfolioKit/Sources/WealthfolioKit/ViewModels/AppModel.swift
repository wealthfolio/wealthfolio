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

    private static let privacyKey = "privacy.hidesAmounts"
    private let defaults: UserDefaults
    private var eventTask: Task<Void, Never>?

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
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
    public func start(profile: ProfileInfo? = nil, password: String? = nil) async {
        guard session == nil else { return }
        phase = .launching
        do {
            let session = try await CoreSession.open(profileId: profile?.id, password: password)
            self.session = session
            listen(to: session.events)
            let settings = try await session.core.getSettings()
            self.settings = settings
            phase = settings.onboardingCompleted ? .ready : .onboarding
            if settings.onboardingCompleted {
                refreshInBackground()
            }
        } catch BridgeError.Profile(let code, let message) {
            await showProfileStep(code: code, message: message, profile: profile)
        } catch {
            phase = .failed(displayMessage(for: error))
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
