import Foundation
import Observation
import WealthfolioBridge

// Add-ons run in a web view (see docs/addons.md). Everything here goes through
// the same commands the desktop app's add-on screens use, answered by
// `invoke_host_command` in the Rust bridge; Swift only decodes and shows.

/// A command's error, carrying the core's public code when it has one.
public struct HostCommandError: LocalizedError, Equatable {
    public let code: String

    public var errorDescription: String? {
        switch code {
        case "ADDON_MANIFEST_MISSING": L10n.t("common:backendErrors.addonManifestMissing")
        case "ADDON_MAIN_FILE_MISSING": L10n.t("common:backendErrors.addonMainFileMissing")
        case "ADDON_NEEDS_NEWER_VERSION": L10n.t("common:backendErrors.addonNeedsNewerVersion")
        case "not_implemented": L10n.t("common:backendErrors.unavailable")
        case "internal_error": L10n.t("common:backendErrors.internal")
        // Package refusals arrive as readable sentences from the core.
        default: code
        }
    }
}

public enum HostCommands {
    /// Runs one host command with JSON-ready arguments; returns its raw JSON reply.
    public static func reply(
        _ core: any WealthfolioCoreProtocol,
        _ command: String,
        _ args: [String: Any] = [:]
    ) async -> String {
        let data = (try? JSONSerialization.data(withJSONObject: args)) ?? Data("{}".utf8)
        return await core.invokeHostCommand(command: command, argsJson: String(decoding: data, as: UTF8.self))
    }

    /// Runs one host command and decodes its value.
    public static func call<T: Decodable>(
        _ core: any WealthfolioCoreProtocol,
        _ command: String,
        _ args: [String: Any] = [:],
        as type: T.Type = T.self
    ) async throws -> T {
        let reply = await reply(core, command, args)
        let envelope = try JSONDecoder().decode(Envelope<T>.self, from: Data(reply.utf8))
        if let error = envelope.error { throw HostCommandError(code: error.code) }
        guard let value = envelope.ok else { throw HostCommandError(code: "internal_error") }
        return value
    }

    /// Runs a command whose value is empty.
    public static func run(
        _ core: any WealthfolioCoreProtocol,
        _ command: String,
        _ args: [String: Any] = [:]
    ) async throws {
        let reply = await reply(core, command, args)
        struct ErrorOnly: Decodable { let error: ErrorValue? }
        if let error = try JSONDecoder().decode(ErrorOnly.self, from: Data(reply.utf8)).error {
            throw HostCommandError(code: error.code)
        }
    }

    private struct Envelope<T: Decodable>: Decodable {
        let ok: T?
        let error: ErrorValue?
    }

    /// Text, `{"ServiceError": {"errorCode": …}}` or `{"errorCode": …}`.
    private struct ErrorValue: Decodable {
        let code: String

        init(from decoder: Decoder) throws {
            let container = try decoder.singleValueContainer()
            if let text = try? container.decode(String.self) {
                code = text
                return
            }
            struct Public: Decodable { let errorCode: String? }
            struct Wrapped: Decodable {
                let ServiceError: Public?
                let errorCode: String?
            }
            let wrapped = try container.decode(Wrapped.self)
            code = wrapped.ServiceError?.errorCode ?? wrapped.errorCode ?? "internal_error"
        }
    }
}

// MARK: - Records (the same JSON the desktop screens read)

public struct AddonFunctionPermission: Codable, Hashable, Sendable {
    public let name: String
    public let isDeclared: Bool
    public let isDetected: Bool
}

public struct AddonPermission: Codable, Hashable, Sendable {
    public let category: String
    public let functions: [AddonFunctionPermission]
    public let purpose: String
}

public struct AddonNetworkAccess: Codable, Hashable, Sendable {
    public let allowedHosts: [String]?
    public let approvedHosts: [String]?
}

public struct AddonManifest: Codable, Hashable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let version: String
    public let description: String?
    public let author: String?
    public let enabled: Bool?
    public let permissions: [AddonPermission]?
    public let network: AddonNetworkAccess?

    /// Baseline capabilities are implicit and never asked for (`isBaselineCategory` in the SDK).
    public static let baselineCategories: Set<String> = ["ui", "query", "toast", "logger", "storage"]

    public var consentPermissions: [AddonPermission] {
        (permissions ?? []).filter { !Self.baselineCategories.contains($0.category) }
    }

    public var networkHosts: [String] { Array(Set(network?.allowedHosts ?? [])).sorted() }

    /// The hosts already approved, among those it asks for (the desktop dialog's default).
    public var approvedNetworkHosts: [String] {
        (network?.approvedHosts ?? []).filter { networkHosts.contains($0) }
    }
}

public struct InstalledAddon: Codable, Hashable, Sendable, Identifiable {
    public let metadata: AddonManifest
    public var id: String { metadata.id }
    public var isEnabled: Bool { metadata.enabled != false }
}

public struct ExtractedAddon: Decodable, Sendable {
    public let metadata: AddonManifest
}

public struct AddonStoreListing: Codable, Hashable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let version: String
    public let description: String
    public let author: String
    public let downloads: Int?
    public let rating: Double?
    public let reviewCount: Int?
    public let status: String?
    public let images: [String]?
    public let tags: [String]?

    public var isInstallable: Bool { status == nil || status == "active" }
}

public struct AddonUpdateCheck: Codable, Hashable, Sendable {
    public struct Info: Codable, Hashable, Sendable {
        public let latestVersion: String
        public let updateAvailable: Bool
        public let isCritical: Bool?
    }

    public let addonId: String
    public let updateInfo: Info
}

/// A link an add-on put in the menu, as the host page reports it.
public struct AddonPageLink: Codable, Hashable, Sendable, Identifiable {
    public let id: String
    public let addonId: String
    public let title: String
    public let href: String
    public let order: Double
}

// MARK: - Screens' model

@MainActor
@Observable
public final class AddonsModel {
    public private(set) var installed: LoadState<[InstalledAddon]> = .loading
    public private(set) var store: LoadState<[AddonStoreListing]> = .loading
    public private(set) var updates: [String: AddonUpdateCheck] = [:]

    public init() {}

    public func loadInstalled(core: any WealthfolioCoreProtocol) async {
        do {
            let addons = try await HostCommands.call(core, "list_installed_addons", as: [InstalledAddon].self)
            installed = .loaded(addons.sorted { $0.metadata.name.localizedCompare($1.metadata.name) == .orderedAscending })
        } catch {
            installed = .failed(displayMessage(for: error))
        }
    }

    public func loadStore(core: any WealthfolioCoreProtocol) async {
        do {
            store = .loaded(try await HostCommands.call(core, "fetch_addon_store_listings", as: [AddonStoreListing].self))
        } catch {
            store = .failed(displayMessage(for: error))
        }
    }

    public func checkUpdates(core: any WealthfolioCoreProtocol) async {
        guard let results = try? await HostCommands.call(core, "check_all_addon_updates", as: [AddonUpdateCheck].self)
        else { return }
        updates = Dictionary(results.map { ($0.addonId, $0) }, uniquingKeysWith: { first, _ in first })
    }

    // Each step is the desktop screen's call, in the desktop's order.

    public func toggle(_ addon: InstalledAddon, core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "toggle_addon", ["addonId": addon.id, "enabled": !addon.isEnabled])
    }

    public func uninstall(_ addon: InstalledAddon, core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "uninstall_addon", ["addonId": addon.id])
    }

    public func stage(storeId: String, core: any WealthfolioCoreProtocol) async throws -> AddonManifest {
        try await HostCommands.call(core, "download_addon_to_staging", ["addonId": storeId], as: ExtractedAddon.self).metadata
    }

    public func installStaged(id: String, approvedHosts: [String], core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "install_addon_from_staging", [
            "addonId": id, "enableAfterInstall": true, "approvedNetworkHosts": approvedHosts,
        ])
    }

    public func discardStaged(id: String, core: any WealthfolioCoreProtocol) async {
        try? await HostCommands.run(core, "clear_addon_staging", ["addonId": id])
    }

    public func inspect(zip: Data, core: any WealthfolioCoreProtocol) async throws -> AddonManifest {
        try await HostCommands.call(
            core, "extract_addon_zip", ["zipDataB64": zip.base64EncodedString()], as: ExtractedAddon.self
        ).metadata
    }

    public func install(zip: Data, approvedHosts: [String], core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "install_addon_zip", [
            "zipDataB64": zip.base64EncodedString(), "enableAfterInstall": true, "approvedNetworkHosts": approvedHosts,
        ])
    }

    public func update(_ addon: InstalledAddon, core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "update_addon_from_store_by_id", ["addonId": addon.id])
    }

    public func approveHosts(_ hosts: [String], for addon: InstalledAddon, core: any WealthfolioCoreProtocol) async throws {
        try await HostCommands.run(core, "update_addon_network_approvals", [
            "addonId": addon.id, "approvedNetworkHosts": hosts,
        ])
    }
}
