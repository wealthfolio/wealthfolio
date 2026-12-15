import SwiftUI

/// One theme's values, as `scripts/generate-themes.py` reads them from the
/// web's definition of the theme (`GeneratedThemes.swift`). Every colour
/// follows the light or dark appearance.
struct ThemeTokens: Identifiable, Sendable {
    /// How a card is drawn: filled, edged and shadowed as the web draws it,
    /// or the native app's glass.
    enum CardSurface: Sendable {
        case solid, glass
    }

    /// One layer of a card's shadow.
    struct Shadow: Sendable {
        let color: Color
        let radius: CGFloat
        let y: CGFloat

        init(rgb: UInt32, opacity: Double, radius: CGFloat, y: CGFloat) {
            color = Color(light: rgb, dark: rgb).opacity(opacity)
            self.radius = radius
            self.y = y
        }
    }

    /// As the profile's settings save it ("signature").
    let id: String
    /// As the web's picker names it. Theme names are not translated.
    let name: String
    /// "font-sans", "font-serif" or "font-mono": the font picking the theme
    /// sets, which stays the user's to change.
    let suggestedFont: String?
    /// "light" or "dark" when the theme is designed for one mode.
    let designedFor: String?

    /// The page's tone, top to bottom.
    let pageTop: Color
    let pageBottom: Color
    let card: Color
    let foreground: Color
    let mutedForeground: Color
    let border: Color
    let secondary: Color
    let muted: Color
    /// Under the pointer, or picked with the keyboard.
    let accent: Color
    /// Tooltips and popovers, over cards.
    let popover: Color
    let primary: Color
    let primaryForeground: Color
    let success: Color
    let destructive: Color
    let warning: Color
    let info: Color
    /// Losses when the gain colours setting draws them in blue.
    let lossBlue: Color
    let netWorth: Color
    let spending: Color
    /// Spending's bars, top and bottom.
    let spendingDeep: Color
    let spendingMid: Color
    /// The segmented control's thumb.
    let thumb: Color
    let chartStone: Color
    /// The Investments value chart; `nil` follows gains.
    let investments: Color?
    /// The chart palette, in order: nine colours.
    let chart: [Color]

    let cardSurface: CardSurface
    let cardRadius: CGFloat
    /// The line around a solid card; `nil` draws none.
    let cardBorder: Color?
    let cardShadow: [Shadow]
    let cardShadowDark: [Shadow]

    /// New profiles start on Signature, and a theme this app does not draw
    /// shows it (`DEFAULT_THEME_ID` in `crates/core`).
    static let fallback = signature

    /// The theme a saved ID names, or the fallback.
    static func named(_ id: String?) -> ThemeTokens {
        all.first { $0.id == id } ?? fallback
    }
}

/// Which colours gains and losses take (`GAIN_COLORS` in `crates/core`).
enum GainColors: String, CaseIterable, Sendable {
    case greenUp = "green-up"
    case redUp = "red-up"
    case redUpBlueDown = "red-up-blue-down"
}

/// The fonts a profile can pick, as the settings save them. Each uses
/// Apple's font of that kind, which grows with the text size setting.
enum ThemeFont: String, CaseIterable, Sendable {
    case sans = "font-sans"
    case serif = "font-serif"
    case mono = "font-mono"

    var design: Font.Design {
        switch self {
        case .sans: .default
        case .serif: .serif
        case .mono: .monospaced
        }
    }
}
