import Foundation
import WealthfolioBridge

/// What a screen is showing: nothing yet, a load in flight, data, or an error.
public enum LoadState<Value> {
    case idle
    case loading
    case loaded(Value)
    case failed(String)

    public var value: Value? {
        if case .loaded(let value) = self { return value }
        return nil
    }

    public var isLoading: Bool {
        if case .loading = self { return true }
        return false
    }

    public var errorMessage: String? {
        if case .failed(let message) = self { return message }
        return nil
    }
}

extension LoadState: Sendable where Value: Sendable {}

/// The text to show for an error that crossed the bridge. Core messages are the
/// same user-facing texts the desktop app shows.
public func displayMessage(for error: any Error) -> String {
    if let bridgeError = error as? BridgeError {
        switch bridgeError {
        case .Validation(let message), .Setup(let message):
            return message
        case .Core(_, let message), .Profile(_, let message):
            return message
        case .Cancelled:
            return L10n.t("native:error_title")
        }
    }
    return error.localizedDescription
}
