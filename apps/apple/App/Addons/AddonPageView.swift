import SwiftUI
import WealthfolioKit
import WebKit

/// One add-on page: the shared add-on web view, moved into this screen while
/// it is open, showing the page at `href` (as the web app's add-on route does).
struct AddonPageView: View {
    let href: String
    @Environment(AddonHost.self) private var host

    var body: some View {
        ZStack {
            Theme.pageTop.ignoresSafeArea()
            if let webView = host.webView {
                WebViewSlot(webView: webView)
                    .onAppear { host.show(href: href) }
                    .onDisappear { host.hide(href: href) }
            }
            switch host.routeStatus {
            case .loading where !host.isReady:
                ProgressView()
            case .failed(let message):
                ErrorStateView(message: message) { host.retry() }
                    .background(Theme.pageTop)
            default:
                EmptyView()
            }
        }
        .navigationTitle(host.title(forHref: href) ?? L10n.t("settings:addon_card_addon_page"))
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}

/// Keeps the add-on web view in the window while no add-on page is open, so
/// add-ons keep running in the background as they do on desktop.
struct AddonWebViewParking: View {
    @Environment(AddonHost.self) private var host

    var body: some View {
        if let webView = host.webView {
            WebViewSlot(webView: webView, parked: true)
                .frame(width: 1, height: 1)
                .opacity(0.01)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// Holds the shared web view. The most recently shown slot owns it; a parked
/// slot takes it back when no page slot remains.
private struct WebViewSlot {
    let webView: WKWebView
    var parked = false

    @MainActor
    final class Coordinator {
        static var pageSlots: [WeakSlot] = []
        static weak var parking: SlotView?

        struct WeakSlot { weak var view: SlotView? }

        static func claim(_ slot: SlotView, webView: WKWebView) {
            slot.embed(webView)
        }

        static func release(_ slot: SlotView, webView: WKWebView) {
            pageSlots.removeAll { $0.view == nil || $0.view === slot }
            if webView.superview === slot {
                if let next = pageSlots.last?.view {
                    next.embed(webView)
                } else {
                    parking?.embed(webView)
                }
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    @MainActor
    func makeSlot() -> SlotView {
        let slot = SlotView()
        if parked {
            Coordinator.parking = slot
            if webView.superview == nil { slot.embed(webView) }
        } else {
            Coordinator.pageSlots.append(.init(view: slot))
            Coordinator.claim(slot, webView: webView)
        }
        return slot
    }
}

#if os(iOS)
final class SlotView: UIView {
    func embed(_ webView: WKWebView) {
        webView.removeFromSuperview()
        webView.frame = bounds
        webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(webView)
    }
}

extension WebViewSlot: UIViewRepresentable {
    func makeUIView(context: Context) -> SlotView { makeSlot() }
    func updateUIView(_ view: SlotView, context: Context) {}
    static func dismantleUIView(_ view: SlotView, coordinator: Coordinator) {
        guard let webView = view.subviews.compactMap({ $0 as? WKWebView }).first else {
            Coordinator.pageSlots.removeAll { $0.view == nil || $0.view === view }
            return
        }
        if Coordinator.parking === view { return }
        Coordinator.release(view, webView: webView)
    }
}
#else
final class SlotView: NSView {
    func embed(_ webView: WKWebView) {
        webView.removeFromSuperview()
        webView.frame = bounds
        webView.autoresizingMask = [.width, .height]
        addSubview(webView)
    }
}

extension WebViewSlot: NSViewRepresentable {
    func makeNSView(context: Context) -> SlotView { makeSlot() }
    func updateNSView(_ view: SlotView, context: Context) {}
    static func dismantleNSView(_ view: SlotView, coordinator: Coordinator) {
        guard let webView = view.subviews.compactMap({ $0 as? WKWebView }).first else {
            Coordinator.pageSlots.removeAll { $0.view == nil || $0.view === view }
            return
        }
        if Coordinator.parking === view { return }
        Coordinator.release(view, webView: webView)
    }
}
#endif
