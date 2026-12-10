import Foundation
import WealthfolioBridge

/// The app's data folder, laid out as the desktop app's (`profiles.json`,
/// `app.db`, `profiles/<id>/`) and in the same place: Application Support
/// under the bundle identifier, where Tauri keeps its `app_data_dir`. Under
/// the desktop app's bundle identifier the native app opens that data in place.
public enum DataLocation {
    /// Selects the folder and the keychain namespace, as on desktop.
    public static var appIdentifier: String {
        Bundle.main.bundleIdentifier ?? "com.teymz.wealthfolio.native"
    }

    /// Debug runs on a database copy: `-WealthfolioDataDirectory <path>`.
    static var copiedFolder: String? {
        #if DEBUG
        if let path = UserDefaults.standard.string(forKey: "WealthfolioDataDirectory"),
           !path.isEmpty {
            return path
        }
        #endif
        return nil
    }

    public static func directory(fileManager: FileManager = .default) throws -> URL {
        if let path = copiedFolder {
            let directory = URL(filePath: path, directoryHint: .isDirectory)
            try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
            return directory
        }
        let directory = try fileManager.url(
            for: .applicationSupportDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        ).appending(path: appIdentifier, directoryHint: .isDirectory)
        try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }
}

/// Forwards core events (sent on a Rust thread) into an `AsyncStream`.
final class CoreEventRelay: CoreEventListener, @unchecked Sendable {
    private let continuation: AsyncStream<CoreEvent>.Continuation

    init(continuation: AsyncStream<CoreEvent>.Continuation) {
        self.continuation = continuation
    }

    func onEvent(event: CoreEvent) {
        continuation.yield(event)
    }
}

/// An open core plus its event stream. One per process: the core holds a
/// lock on the database file.
public final class CoreSession: Sendable {
    public let core: any WealthfolioCoreProtocol
    public let events: AsyncStream<CoreEvent>

    init(core: WealthfolioCore) {
        self.core = core
        let (stream, continuation) = AsyncStream<CoreEvent>.makeStream(
            bufferingPolicy: .bufferingNewest(32)
        )
        self.events = stream
        core.setEventListener(listener: CoreEventRelay(continuation: continuation))
    }

    /// Closes the database before the process exits, waiting at most a few
    /// seconds; the core answers `Cancelled` afterwards. An encrypted pool
    /// still open at exit can crash the app, as it did on desktop (#1890).
    public func releaseForExit() {
        core.releaseForExit()
    }

    /// Opens a profile's database (creating and migrating it on first launch)
    /// off the main thread. With no `profileId` the only profile opens, as on
    /// desktop; otherwise `BridgeError.Profile` says what is needed.
    public static func open(
        profileId: String? = nil,
        password: String? = nil,
        marketDataEnabled: Bool = true
    ) async throws -> CoreSession {
        let directory = try DataLocation.directory()
        let config = CoreConfig(
            dataDir: directory.path(percentEncoded: false),
            appIdentifier: DataLocation.appIdentifier,
            profileId: profileId,
            password: password,
            // A copy's profiles.json may still name the original database.
            folderDatabase: DataLocation.copiedFolder != nil,
            marketDataEnabled: marketDataEnabled
        )
        let core = try await Task.detached(priority: .userInitiated) {
            try WealthfolioCore.open(config: config)
        }.value
        return CoreSession(core: core)
    }
}

/// The profiles in the app's data folder, for the chooser.
public func availableProfiles() async throws -> [ProfileInfo] {
    let directory = try DataLocation.directory()
    return try await Task.detached(priority: .userInitiated) {
        try listProfiles(
            dataDir: directory.path(percentEncoded: false),
            appIdentifier: DataLocation.appIdentifier
        )
    }.value
}
