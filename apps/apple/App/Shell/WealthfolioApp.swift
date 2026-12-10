import SwiftUI
import WealthfolioKit

@main
struct WealthfolioApp: App {
    @State private var app = AppModel()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(app)
                .preferredColorScheme(colorScheme)
                .task { await app.start() }
        }
        .onChange(of: scenePhase) { _, phase in
            // Prices move while the app is away: refresh on return, as the
            // desktop app's periodic update does.
            if phase == .active, app.phase == .ready {
                app.refreshInBackground()
            }
        }
    }

    private var colorScheme: ColorScheme? {
        switch app.settings?.theme {
        case "light": .light
        case "dark": .dark
        default: nil
        }
    }
}
