import Foundation
import WealthfolioBridge

/// Where the native app keeps its database: the App Group container, so a
/// future widget extension can open the same file. Falls back to Application
/// Support when the entitlement is missing (e.g. an unsigned debug build).
public enum DataLocation {
    public static let appGroupIdentifier = "group.com.teymz.wealthfolio"

    public static func directory(fileManager: FileManager = .default) throws -> URL {
        let base: URL
        if let group = fileManager.containerURL(
            forSecurityApplicationGroupIdentifier: appGroupIdentifier
        ) {
            base = group
                .appending(path: "Library", directoryHint: .isDirectory)
                .appending(path: "Application Support", directoryHint: .isDirectory)
        } else {
            base = try fileManager.url(
                for: .applicationSupportDirectory,
                in: .userDomainMask,
                appropriateFor: nil,
                create: true
            )
        }
        let directory = base.appending(path: "Wealthfolio", directoryHint: .isDirectory)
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

    /// Opens the database (creating and migrating it on first launch) off the
    /// main thread.
    public static func open(marketDataEnabled: Bool = true) async throws -> CoreSession {
        let directory = try DataLocation.directory()
        let config = CoreConfig(
            dataDir: directory.path(percentEncoded: false),
            marketDataEnabled: marketDataEnabled
        )
        let core = try await Task.detached(priority: .userInitiated) {
            try WealthfolioCore.open(config: config)
        }.value
        return CoreSession(core: core)
    }
}
