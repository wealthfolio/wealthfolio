import SwiftUI

/// The theme, gain colours and font in use: the open profile's, or the
/// defaults while none is open. Views read them through `Theme`, and a view
/// that does is drawn again when one of them changes.
@MainActor
@Observable
final class ThemeStore {
    static let shared = ThemeStore()

    private(set) var tokens = ThemeTokens.fallback
    private(set) var gainColors = GainColors.greenUp
    private(set) var font = ThemeFont.sans

    /// Takes the saved settings. An ID or name this version does not know
    /// falls back to the default; the saved value is left alone.
    func apply(themeId: String?, gainColors: String?, font: String?) {
        let tokens = ThemeTokens.named(themeId)
        if tokens.id != self.tokens.id { self.tokens = tokens }
        let gainColors = gainColors.flatMap(GainColors.init) ?? .greenUp
        if gainColors != self.gainColors { self.gainColors = gainColors }
        let font = font.flatMap(ThemeFont.init) ?? .sans
        if font != self.font { self.font = font }
    }
}
