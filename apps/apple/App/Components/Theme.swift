import SwiftUI
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

/// The Signature theme's tokens (`apps/frontend/src/themes/definitions/signature.css`):
/// a pale grey page, near-white cards lifted by a hairline and soft shadows,
/// charcoal actions, and green kept to gains.
enum Theme {
    static let pageTop = Color(light: 0xFAFAFA, dark: 0x121213)
    static let pageBottom = Color(light: 0xF6F6F6, dark: 0x0D0D0E)
    static let card = Color(light: 0xFDFDFD, dark: 0x1A1A1C)
    static let foreground = Color(light: 0x121212, dark: 0xF4F4F5)
    static let mutedForeground = Color(light: 0x5C5C5C, dark: 0xA3A3A8)
    static let border = Color(light: 0xECECEC, dark: 0x262629)
    static let secondary = Color(light: 0xE8E8E8, dark: 0x28282B)
    static let primary = Color(light: 0x2A2A2A, dark: 0xF5F5F5)
    static let primaryForeground = Color(light: 0xFFFFFF, dark: 0x0B0B0B)
    static let gain = Color(light: 0x357941, dark: 0x86C09C)
    static let loss = Color(light: 0xB3261E, dark: 0xF08A7E)
    static let warning = Color(light: 0x8A5A12, dark: 0xE8B262)
    /// Statuses and errors. Gain and loss share these hues today but are kept
    /// apart, as on the web, so a red-up gain setting can swap only them.
    static let success = Color(light: 0x357941, dark: 0x86C09C)
    static let destructive = Color(light: 0xB3261E, dark: 0xF08A7E)
    /// The segmented control's glass thumb.
    static let thumb = Color(light: 0xFFFFFF, dark: 0x2C2C30)

    static let cardRadius: CGFloat = 16
    static let pageInset: CGFloat = 16
}

extension Color {
    /// A color that follows the light or dark appearance.
    init(light: UInt32, dark: UInt32) {
        #if canImport(UIKit)
        self.init(uiColor: UIColor { traits in
            UIColor(rgb: traits.userInterfaceStyle == .dark ? dark : light)
        })
        #else
        self.init(nsColor: NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return NSColor(rgb: isDark ? dark : light)
        })
        #endif
    }
}

#if canImport(UIKit)
private extension UIColor {
    convenience init(rgb: UInt32) {
        self.init(
            red: CGFloat((rgb >> 16) & 0xFF) / 255,
            green: CGFloat((rgb >> 8) & 0xFF) / 255,
            blue: CGFloat(rgb & 0xFF) / 255,
            alpha: 1
        )
    }
}
#else
private extension NSColor {
    convenience init(rgb: UInt32) {
        self.init(
            srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255,
            green: CGFloat((rgb >> 8) & 0xFF) / 255,
            blue: CGFloat(rgb & 0xFF) / 255,
            alpha: 1
        )
    }
}
#endif

/// The page: a faint top-to-bottom tone.
struct PageBackground: View {
    var body: some View {
        LinearGradient(colors: [Theme.pageTop, Theme.pageBottom], startPoint: .top, endPoint: .bottom)
            .ignoresSafeArea()
    }
}

/// A card: near-white, a half-pixel hairline and soft layered shadows in
/// light; a step lighter than the page with a glass rim in dark.
struct CardSurface: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    var padding: CGFloat

    func body(content: Content) -> some View {
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: Theme.cardRadius, style: .continuous)
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                shape
                    .fill(Theme.card)
                    .shadow(color: .black.opacity(dark ? 0.3 : 0.03), radius: 1, y: 1)
                    .shadow(color: .black.opacity(dark ? 0.45 : 0.06), radius: dark ? 16 : 12, y: dark ? 10 : 6)
            }
            .overlay {
                shape.strokeBorder(dark ? Color.white.opacity(0.07) : Color.black.opacity(0.05), lineWidth: 0.5)
            }
    }
}

extension View {
    func card(padding: CGFloat = 16) -> some View {
        modifier(CardSurface(padding: padding))
    }

    /// Lists and forms on the Signature page instead of the grouped grey.
    func signaturePage() -> some View {
        scrollContentBackground(.hidden)
            .background(PageBackground())
    }
}

/// The small uppercase label above a figure ("TOTAL VALUE · 3M").
struct Eyebrow: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(verbatim: text)
            .textCase(.uppercase)
            .font(.caption2.weight(.semibold))
            .tracking(1.2)
            .foregroundStyle(Theme.mutedForeground.opacity(0.85))
            .lineLimit(1)
    }
}

/// A section title above cards ("Accounts").
struct SectionTitle: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(verbatim: text)
            .font(.title3.weight(.bold))
            .tracking(-0.3)
            .foregroundStyle(Theme.foreground)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 12)
    }
}

/// Pill chips with a glass thumb on the selected one, as the web's
/// segmented controls and period selector draw them.
struct ChipPicker<Value: Hashable>: View {
    let options: [(value: Value, label: String)]
    @Binding var selection: Value
    /// A pill that hugs its labels on a grey track (the page switcher in a
    /// header) instead of chips that share the full width.
    var compact = false
    @Environment(\.colorScheme) private var colorScheme
    @Namespace private var thumb

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.value) { option in
                let selected = option.value == selection
                Button {
                    withAnimation(.snappy(duration: 0.25)) { selection = option.value }
                } label: {
                    Text(verbatim: option.label)
                        .font(.footnote.weight(selected ? .semibold : .medium))
                        .monospacedDigit()
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .foregroundStyle(selected ? Theme.foreground : Theme.mutedForeground)
                        .padding(.vertical, compact ? 6 : 7)
                        .padding(.horizontal, compact ? 12 : 4)
                        .frame(maxWidth: compact ? nil : .infinity)
                        .background {
                            if selected {
                                Capsule()
                                    .fill(Theme.thumb)
                                    .overlay {
                                        Capsule().strokeBorder(
                                            colorScheme == .dark ? Color.white.opacity(0.1) : Color.black.opacity(0.07),
                                            lineWidth: 1
                                        )
                                    }
                                    .shadow(color: .black.opacity(colorScheme == .dark ? 0.5 : 0.1), radius: 3, y: 2)
                                    .matchedGeometryEffect(id: "thumb", in: thumb)
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(compact ? 3 : 0)
        .background {
            if compact { Capsule().fill(Theme.secondary) }
        }
        .sensoryFeedback(.selection, trigger: selection)
    }
}
