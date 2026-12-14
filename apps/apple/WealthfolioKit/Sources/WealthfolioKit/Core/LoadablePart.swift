import Foundation
import Observation

/// One part of a page, loaded on its own: a part that fails or is slow leaves
/// the others on screen, and only the views reading it redraw.
///
/// A reload keeps what is shown until the new value arrives. A load that a
/// newer one overtook, or whose task was cancelled, is dropped.
@MainActor
@Observable
public final class LoadablePart<Value: Sendable> {
    public private(set) var value: Value?
    public private(set) var errorMessage: String?
    public private(set) var isLoading = false
    /// The value belongs to what was shown before (another period or
    /// portfolio) and is being replaced.
    public private(set) var isStale = false

    @ObservationIgnored private var key: AnyHashable?
    @ObservationIgnored private var generation = 0

    public init() {}

    /// Nothing to show yet, and nothing went wrong.
    public var isWaiting: Bool { value == nil && errorMessage == nil }

    /// Loads the value `key` names. After a failure the last value stays only
    /// if it is for the same key.
    public func load(
        for key: some Hashable & Sendable,
        _ work: @Sendable () async throws -> Value
    ) async {
        generation += 1
        let current = generation
        let key = AnyHashable(key)
        isLoading = true
        if value != nil, self.key != key { isStale = true }
        let result: Result<Value, any Error>
        do {
            result = .success(try await work())
        } catch {
            result = .failure(error)
        }
        guard current == generation else { return }
        isLoading = false
        guard !Task.isCancelled else { return }
        switch result {
        case .success(let value):
            self.value = value
            errorMessage = nil
        case .failure(is CancellationError):
            return
        case .failure(let error):
            if self.key != key { value = nil }
            errorMessage = displayMessage(for: error)
        }
        self.key = key
        isStale = false
    }
}
