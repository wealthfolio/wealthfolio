import SwiftUI
import WealthfolioBridge
import WealthfolioKit
import WebKit

/// Runs add-ons the way the desktop app does: one web view loads the add-on
/// host page (the web app's own add-on host code, built by
/// `scripts/build-addon-host.sh`), which runs each add-on in the same
/// sandboxed iframe. This class only relays: the host page's `invoke` calls go
/// to the Rust bridge unchanged, and its notices (pages, toasts, links) come
/// back here. See docs/addons.md.
@MainActor
@Observable
final class AddonHost: NSObject {
    static let scheme = "wealthfolio-addons"
    private static let origin = "\(scheme)://app"

    struct Toast: Identifiable, Equatable {
        let id = UUID()
        let style: String
        let title: String
        let description: String?
    }

    struct ExternalUrlRequest: Identifiable, Equatable {
        let id = UUID()
        let addonName: String
        let host: String
        let returnsResult: Bool
    }

    enum RouteStatus: Equatable {
        case idle, loading
        case failed(String)
    }

    private(set) var pages: [AddonPageLink] = []
    private(set) var isReady = false
    private(set) var routeStatus: RouteStatus = .idle
    var toast: Toast?
    var externalUrlRequest: ExternalUrlRequest?

    /// Set when an add-on links to one of the app's own screens.
    var appRouteRequest: String?
    /// Called after an add-on changed data through the host API.
    var onDataChange: () -> Void = {}

    @ObservationIgnored private(set) var webView: WKWebView?
    @ObservationIgnored private var core: (any WealthfolioCoreProtocol)?
    @ObservationIgnored private var shownHref: String?
    @ObservationIgnored private var routeTitles: [String: String] = [:]

    /// Loads the host page once the core is open. Safe to call again.
    func start(core: any WealthfolioCoreProtocol, theme: String, language: String) {
        guard webView == nil, let root = Self.bundleRoot else { return }
        self.core = core

        let configuration = WKWebViewConfiguration()
        // Add-ons get no cookies or site storage; their data lives in the core.
        configuration.websiteDataStore = .nonPersistent()
        configuration.setURLSchemeHandler(BundleSchemeHandler(root: root), forURLScheme: Self.scheme)
        configuration.userContentController.addScriptMessageHandler(
            Relay(host: self), contentWorld: .page, name: "wealthfolio"
        )
        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.uiDelegate = self
        #if DEBUG
        webView.isInspectable = true
        #endif
        #if os(iOS)
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.isScrollEnabled = false
        webView.isOpaque = false
        webView.backgroundColor = .clear
        #else
        webView.setValue(false, forKey: "drawsBackground")
        #endif
        self.webView = webView

        var components = URLComponents(string: "\(Self.origin)/index.html")!
        components.queryItems = [
            URLQueryItem(name: "theme", value: theme),
            URLQueryItem(name: "lang", value: language),
        ]
        webView.load(URLRequest(url: components.url!))
    }

    /// Ends every add-on when its profile closes; `start` runs the next
    /// profile's.
    func stop() {
        guard webView != nil else { return }
        webView?.stopLoading()
        webView = nil
        core = nil
        isReady = false
        pages = []
        routeTitles = [:]
        shownHref = nil
        routeStatus = .idle
        toast = nil
        externalUrlRequest = nil
    }

    /// The bundled host page, or nil when the build left it out.
    private static var bundleRoot: URL? {
        Bundle.main.url(forResource: "AddonHost", withExtension: nil)
    }

    static var isBundled: Bool { bundleRoot != nil }

    func title(forHref href: String) -> String? {
        pages.first { $0.href == href }?.title ?? routeTitles[href]
    }

    // MARK: Calls into the host page

    func show(href: String) {
        shownHref = href
        routeStatus = .loading
        call("wfHost.show(\(Self.jsString(href)))")
    }

    func hide(href: String) {
        guard shownHref == href else { return }
        shownHref = nil
        routeStatus = .idle
        call("wfHost.hide()")
    }

    func retry() {
        routeStatus = .loading
        call("wfHost.retry()")
    }

    /// Restarts every add-on after an install, update, toggle or removal, as
    /// the desktop add-on screens do.
    func reload() async {
        guard isReady, let webView else { return }
        _ = try? await webView.callAsyncJavaScript("await wfHost.reload()", contentWorld: .page)
    }

    func setAppearance(theme: String, language: String) {
        call("wfHost.setAppearance(\(Self.jsString(theme)), \(Self.jsString(language)))")
    }

    /// Forwards a backend event add-ons can subscribe to (`portfolio:update-complete`, …).
    func emit(_ event: String) {
        call("wfHost.emit(\(Self.jsString(event)), null)")
    }

    func settleExternalUrl(_ confirmed: Bool) {
        externalUrlRequest = nil
        call("wfHost.settleExternalUrl(\(confirmed))")
    }

    private func call(_ script: String) {
        guard isReady else { return }
        webView?.evaluateJavaScript(script, completionHandler: nil)
    }

    private static func jsString(_ value: String) -> String {
        let data = (try? JSONSerialization.data(withJSONObject: [value])) ?? Data("[\"\"]".utf8)
        return "\(String(decoding: data, as: UTF8.self))[0]"
    }

    // MARK: Messages from the host page

    fileprivate func receive(_ body: [String: Any]) async -> String? {
        switch body["kind"] as? String {
        case "invoke":
            guard let command = body["command"] as? String else { return nil }
            return await invoke(command, args: body["args"] as? [String: Any] ?? [:])
        case "ready":
            isReady = true
            if let shownHref { show(href: shownHref) }
        case "pages":
            let data = (try? JSONSerialization.data(withJSONObject: body["items"] ?? [])) ?? Data("[]".utf8)
            pages = ((try? JSONDecoder().decode([AddonPageLink].self, from: data)) ?? [])
                .sorted { $0.order < $1.order }
            routeTitles = [:]
            for route in body["routes"] as? [[String: Any]] ?? [] {
                if let href = route["href"] as? String, let title = route["title"] as? String {
                    routeTitles[href] = title
                }
            }
        case "routeStatus":
            if body["status"] as? String == "error" {
                routeStatus = .failed(body["message"] as? String ?? L10n.t("native:error_title"))
            }
        case "toast":
            toast = Toast(
                style: body["style"] as? String ?? "default",
                title: body["title"] as? String ?? "",
                description: body["description"] as? String
            )
        case "confirmExternalUrl":
            externalUrlRequest = ExternalUrlRequest(
                addonName: body["addonName"] as? String ?? "",
                host: body["host"] as? String ?? "",
                returnsResult: body["returnsResult"] as? Bool ?? false
            )
        case "navigate":
            appRouteRequest = body["route"] as? String
        case "invalidate":
            onDataChange()
        default:
            break
        }
        return nil
    }

    /// One `invoke` from the host page. App-shell commands are the app's own,
    /// as they are Tauri's on desktop; everything else is the core's.
    private func invoke(_ command: String, args: [String: Any]) async -> String {
        switch command {
        case "open_external_url":
            // The host page asked the user first (confirmExternalUrl).
            guard let text = args["url"] as? String, let url = URL(string: text),
                  ["https", "http"].contains(url.scheme?.lowercased() ?? "")
            else { return #"{"error":"invalid_input"}"# }
            #if os(iOS)
            await UIApplication.shared.open(url)
            #else
            NSWorkspace.shared.open(url)
            #endif
            return #"{"ok":null}"#
        default:
            guard let core else { return #"{"error":"not_implemented"}"# }
            return await HostCommands.reply(core, command, args)
        }
    }
}

// MARK: - Relay

/// Accepts messages only from the host page itself: add-on iframes run in the
/// same web view and can see the handler, so every message from another frame
/// or origin is refused before it reaches the core.
private final class Relay: NSObject, WKScriptMessageHandlerWithReply {
    weak var host: AddonHost?

    init(host: AddonHost) {
        self.host = host
    }

    @MainActor
    func userContentController(
        _ controller: WKUserContentController,
        didReceive message: WKScriptMessage
    ) async -> (Any?, String?) {
        let origin = message.frameInfo.securityOrigin
        guard message.frameInfo.isMainFrame,
              origin.protocol == AddonHost.scheme,
              origin.host == "app",
              let body = message.body as? [String: Any],
              let host
        else { return (nil, "forbidden") }
        return (await host.receive(body), nil)
    }
}

// MARK: - Navigation

extension AddonHost: WKNavigationDelegate, WKUIDelegate {
    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction
    ) async -> WKNavigationActionPolicy {
        guard let url = action.request.url else { return .cancel }
        if action.targetFrame?.isMainFrame == true {
            // The page never leaves the bundled host.
            return url.scheme == Self.scheme && url.host == "app" ? .allow : .cancel
        }
        // Add-on frames load their sandbox document from srcdoc.
        return ["about", "blob", "data"].contains(url.scheme ?? "") ? .allow : .cancel
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for action: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        nil
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        // The system reclaimed the page; start it again.
        isReady = false
        webView.reload()
    }
}

// MARK: - Bundled files

/// Serves the bundled host page under `wealthfolio-addons://app/`, with the
/// desktop window's content security policy minus its network origins: add-on
/// network calls go through the core's broker, never the page.
private final class BundleSchemeHandler: NSObject, WKURLSchemeHandler {
    private let root: URL

    static let contentSecurityPolicy = [
        "default-src 'self'",
        "script-src 'self' 'sha256-s/UhdlprnzFxx+iXOtDj2n/Jk+MSRz1g/1lyBtFatVw=' 'wasm-unsafe-eval' blob:",
        "style-src 'self' 'unsafe-inline' blob:",
        "img-src 'self' data: blob: https:",
        "font-src 'self' data: blob:",
        "media-src 'self' data: blob:",
        "connect-src 'self'",
        "frame-src 'none'",
        "child-src 'self' blob: about:",
        "object-src 'none'",
        "base-uri 'self'",
        "form-action 'self'",
        "frame-ancestors 'self'",
        "worker-src 'self' blob:",
    ].joined(separator: "; ")

    init(root: URL) {
        self.root = root.standardizedFileURL
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url, url.host == "app" else {
            task.didFailWithError(URLError(.unsupportedURL))
            return
        }
        let path = url.path.isEmpty || url.path == "/" ? "/index.html" : url.path
        let file = root.appendingPathComponent(String(path.dropFirst())).standardizedFileURL
        guard file.path.hasPrefix(root.path + "/"), let data = try? Data(contentsOf: file) else {
            task.didReceive(HTTPURLResponse(url: url, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: [:])!)
            task.didFinish()
            return
        }
        var headers = [
            "Content-Type": Self.mimeType(for: file.pathExtension),
            "Content-Length": String(data.count),
            "Cache-Control": "no-cache",
        ]
        if file.pathExtension == "html" {
            headers["Content-Security-Policy"] = Self.contentSecurityPolicy
        }
        task.didReceive(HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers)!)
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}

    private static func mimeType(for ext: String) -> String {
        switch ext.lowercased() {
        case "html": "text/html; charset=utf-8"
        case "js", "mjs": "text/javascript; charset=utf-8"
        case "css": "text/css; charset=utf-8"
        case "json": "application/json"
        case "svg": "image/svg+xml"
        case "png": "image/png"
        case "woff2": "font/woff2"
        case "woff": "font/woff"
        case "ttf": "font/ttf"
        case "wasm": "application/wasm"
        default: "application/octet-stream"
        }
    }
}
