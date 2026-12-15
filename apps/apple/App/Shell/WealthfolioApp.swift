import SwiftUI
import WealthfolioBridge
import WealthfolioKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

@main
struct WealthfolioApp: App {
    @State private var app: AppModel
    @State private var addons = AddonHost()
    @Environment(\.scenePhase) private var scenePhase

    init() {
        let app = AppModel()
        _app = State(initialValue: app)
        // Registered here, not on a view: on Mac the app can quit with no
        // window open. Posted on the main thread, so the database is closed
        // before the process exits.
        #if os(macOS)
        let terminating = NSApplication.willTerminateNotification
        #else
        let terminating = UIApplication.willTerminateNotification
        #endif
        _ = NotificationCenter.default.addObserver(forName: terminating, object: nil, queue: nil) { _ in
            MainActor.assumeIsolated { app.releaseForExit() }
        }
    }

    var body: some Scene {
        // Named, so the Mac finds the window's saved size again: the name it
        // makes up otherwise changes with every launch.
        WindowGroup(id: "main") {
            ThemedRoot(app: app)
                .preferredColorScheme(colorScheme)
                .task { await app.start() }
                .modifier(AddonHostLifecycle(app: app, addons: addons))
                // Last, so the add-on views the modifier adds see both too.
                .environment(app)
                .environment(addons)
        }
        .onChange(of: scenePhase) { _, phase in
            // Prices move while the app is away: refresh on return, as the
            // desktop app's periodic update does.
            if phase == .active, app.phase == .ready {
                app.refreshInBackground()
            }
        }
        #if os(macOS)
        // The desktop app's first size. The system remembers later ones.
        .defaultSize(width: 1440, height: 960)
        #endif
    }

    private var colorScheme: ColorScheme? {
        switch app.settings?.theme {
        case "light": .light
        case "dark": .dark
        default: nil
        }
    }
}

/// The app's screens in the open profile's theme and font. With no profile
/// open (the launcher, a locked profile) they take the defaults.
private struct ThemedRoot: View {
    let app: AppModel

    /// What the theme is built from, so it is applied when any part changes.
    private var saved: [String?] {
        [app.settings?.themeId, app.settings?.gainColors, app.settings?.font]
    }

    var body: some View {
        RootView()
            #if os(macOS)
            // Text that names no size, such as a form's, is 13 points on
            // the Mac; the desktop app's is 14.
            .font(Theme.textSM)
            #endif
            // Text that names no font, such as a form's, takes the chosen one.
            .fontDesign(Theme.fontDesign)
            .onChange(of: saved, initial: true) {
                ThemeStore.shared.apply(
                    themeId: app.settings?.themeId,
                    gainColors: app.settings?.gainColors,
                    font: app.settings?.font
                )
            }
    }
}

/// Starts add-ons once the app is ready, keeps their appearance and language
/// with the app's, forwards core events to them, and shows what they ask the
/// app to show: toasts and the "open external page?" question.
private struct AddonHostLifecycle: ViewModifier {
    let app: AppModel
    let addons: AddonHost
    @Environment(\.colorScheme) private var colorScheme

    private var theme: String { colorScheme == .dark ? "dark" : "light" }
    private var language: String { app.settings?.language ?? "en" }

    func body(content: Content) -> some View {
        @Bindable var addons = addons
        content
            .background { AddonWebViewParking() }
            .overlay(alignment: .top) { AddonToastBanner() }
            .onChange(of: app.phase, initial: true) { _, phase in
                guard phase == .ready, let core = app.core else { return addons.stop() }
                addons.onDataChange = { [app] in app.noteLocalChange() }
                app.onCoreEvent = { [addons] event in addons.emit(Self.eventName(event)) }
                addons.start(core: core, theme: theme, language: language)
            }
            .onChange(of: theme) { addons.setAppearance(theme: theme, language: language) }
            .onChange(of: language) { addons.setAppearance(theme: theme, language: language) }
            .alert(
                L10n.t("common:addon_open_external_title"),
                isPresented: Binding(
                    get: { addons.externalUrlRequest != nil },
                    set: { if !$0, addons.externalUrlRequest != nil { addons.settleExternalUrl(false) } }
                ),
                presenting: addons.externalUrlRequest
            ) { _ in
                Button(L10n.t("common:cancel"), role: .cancel) { addons.settleExternalUrl(false) }
                Button(L10n.t("common:addon_open_external_confirm")) { addons.settleExternalUrl(true) }
            } message: { request in
                Text(verbatim: Self.externalUrlMessage(request))
            }
    }

    /// The web dialog's text, with the add-on and destination filled in.
    private static func externalUrlMessage(_ request: AddonHost.ExternalUrlRequest) -> String {
        var text = L10n.t("common:addon_open_external_desc")
            .replacingOccurrences(of: "<addon/>", with: request.addonName)
            .replacingOccurrences(of: "<destination/>", with: request.host)
        if request.returnsResult {
            text += " " + L10n.t("common:addon_redirect_flow_note")
        }
        return text
    }

    /// The desktop app's window event for each core event.
    private static func eventName(_ event: CoreEvent) -> String {
        switch event {
        case .marketSyncStarted: "market:sync-start"
        case .marketSyncCompleted: "market:sync-complete"
        case .marketSyncFailed: "market:sync-error"
        case .portfolioUpdateStarted: "portfolio:update-start"
        case .portfolioUpdateFailed: "portfolio:update-error"
        case .portfolioUpdateCompleted: "portfolio:update-complete"
        }
    }
}

/// A toast an add-on (or the add-on host) asked for, shown briefly at the top.
private struct AddonToastBanner: View {
    @Environment(AddonHost.self) private var addons

    var body: some View {
        if let toast = addons.toast {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: toast.title).font(Theme.textSM.weight(.semibold))
                if let description = toast.description, !description.isEmpty {
                    Text(verbatim: description).font(Theme.textNote).foregroundStyle(Theme.mutedForeground)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: Theme.cardRadius))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.cardRadius)
                    .strokeBorder(toast.style == "error" ? Theme.destructive : Theme.border)
            )
            .shadow(color: .black.opacity(0.08), radius: 12, y: 4)
            .padding(.horizontal, Theme.pageInset)
            .transition(.move(edge: .top).combined(with: .opacity))
            .onTapGesture { addons.toast = nil }
            .task(id: toast.id) {
                try? await Task.sleep(for: .seconds(toast.style == "error" ? 8 : 4))
                if addons.toast?.id == toast.id { addons.toast = nil }
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isStaticText)
        }
    }
}
