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
    // The web's type scale (`globals.css`). iPhone and iPad use the system style
    // nearest to each step, which follows the text size setting. The Mac's
    // styles of the same names are 2 to 4 points smaller, so it uses the web's
    // own sizes.
    #if os(macOS)
    static let text2XS = Font.system(size: 11)
    static let textXS = Font.system(size: 12)
    static let textNote = Font.system(size: 12)
    static let textSM = Font.system(size: 14)
    static let textCallout = Font.system(size: 14)
    static let textBase = Font.system(size: 16)
    static let textXL = Font.system(size: 20)
    static let text2XL = Font.system(size: 24)
    static let textDisplay = Font.system(size: 32)
    #else
    static let text2XS = Font.caption2
    static let textXS = Font.caption
    static let textNote = Font.footnote
    static let textSM = Font.subheadline
    static let textCallout = Font.callout
    static let textBase = Font.body
    static let textXL = Font.title3
    static let text2XL = Font.title2
    static let textDisplay = Font.title
    #endif

    /// "Wealthfolio" beside the logo.
    static let wordmark = Font.system(size: 20, weight: .bold, design: .serif)

    static let pageTop = Color(light: 0xFAFAFA, dark: 0x121213)
    static let pageBottom = Color(light: 0xF6F6F6, dark: 0x0D0D0E)
    static let card = Color(light: 0xFDFDFD, dark: 0x1A1A1C)
    static let foreground = Color(light: 0x121212, dark: 0xF4F4F5)
    static let mutedForeground = Color(light: 0x5C5C5C, dark: 0xA3A3A8)
    static let border = Color(light: 0xECECEC, dark: 0x262629)
    static let secondary = Color(light: 0xE8E8E8, dark: 0x28282B)
    /// Under the pointer, or picked with the keyboard.
    static let accent = Color(light: 0xEBEBEB, dark: 0x29292C)
    /// Around a profile's picture under the pointer, or the one picked.
    static let avatarGlow = Color(light: 0xC09A5B, dark: 0xE2BD75).opacity(0.7)
    /// The moulded rim around a profile's picture.
    static let avatarRim = AngularGradient(
        stops: [
            .init(color: Color(light: 0xC2BAD3, dark: 0x827891), location: 0),
            .init(color: Color(light: 0xEDE3D2, dark: 0xC8BDA8), location: 0.18),
            .init(color: Color(light: 0xAD9772, dark: 0x766246), location: 0.33),
            .init(color: Color(light: 0xFFF7DF, dark: 0xE5D2A7), location: 0.46),
            .init(color: Color(light: 0xFFFFFF, dark: 0xF4E9D5), location: 0.53),
            .init(color: Color(light: 0xD9C9AF, dark: 0x9C8A70), location: 0.66),
            .init(color: Color(light: 0xC4BDD9, dark: 0x8C829E), location: 0.82),
            .init(color: Color(light: 0xF1EAF5, dark: 0xD2C9DC), location: 0.94),
            .init(color: Color(light: 0xC2BAD3, dark: 0x827891), location: 1),
        ],
        center: .center,
        angle: .degrees(55)
    )
    static let avatarRimLight = Color(light: 0xFFFFFF, dark: 0xFFF6E8).opacity(0.6)
    static let avatarRimShade = Color(light: 0x67566B, dark: 0x2D243B).opacity(0.35)
    static let avatarShadow = Color(light: 0x66513E, dark: 0x000000).opacity(0.25)
    static let primary = Color(light: 0x2A2A2A, dark: 0xF5F5F5)
    static let primaryForeground = Color(light: 0xFFFFFF, dark: 0x0B0B0B)
    static let gain = Color(light: 0x357941, dark: 0x86C09C)
    static let loss = Color(light: 0xB3261E, dark: 0xF08A7E)
    /// The value chart and wash of each dashboard page. Investments turns to
    /// `loss` below zero.
    static let investments = Color(light: 0x357941, dark: 0x86C09C)
    static let netWorth = Color(light: 0xAA8C3E, dark: 0xD4B66A)
    static let spending = chart1
    static let warning = Color(light: 0x8A5A12, dark: 0xE8B262)
    /// Statuses and errors. Gain and loss share these hues today but are kept
    /// apart, as on the web, so a red-up gain setting can swap only them.
    static let success = Color(light: 0x357941, dark: 0x86C09C)
    static let destructive = Color(light: 0xB3261E, dark: 0xF08A7E)
    static let muted = Color(light: 0xECECEC, dark: 0x202022)
    static let info = Color(light: 0x5B3FC4, dark: 0xB3A3F7)
    /// Tooltips and popovers, over cards.
    static let popover = Color(light: 0xFFFFFF, dark: 0x212123)

    /// Money moved to savings in Spending's figures.
    static let saving = Color(light: 0x6B8E54, dark: 0x6B8E54)
    /// Spending's bars, top to bottom.
    static let spendingBar = [chart1.opacity(0.95), chart4.opacity(0.7)]

    /// The chart palette, in order.
    static let chart1 = Color(light: 0x4F6B92, dark: 0x8EA6CF)
    static let chart2 = Color(light: 0xB89A4C, dark: 0xD4B66A)
    static let chart3 = Color(light: 0x8E7CB3, dark: 0xB2A3D9)
    static let chart4 = Color(light: 0x7B96C9, dark: 0xA8BEE8)
    static let chart5 = Color(light: 0xB74583, dark: 0xDB7FAE)
    static let chart6 = Color(light: 0x2F4F73, dark: 0x5F80B0)
    static let chart7 = Color(light: 0xD2B98A, dark: 0xE8D3A6)
    static let chart8 = Color(light: 0x9C998E, dark: 0xA8A59B)
    static let chart9 = Color(light: 0xB3A2CC, dark: 0xCDBFE8)
    static let chartStone = Color(light: 0xCFCCC6, dark: 0x5A5650)
    static let chart = [chart1, chart2, chart3, chart4, chart5, chart6, chart7, chart8, chart9]

    /// The segmented control's glass thumb.
    static let thumb = Color(light: 0xFFFFFF, dark: 0x2C2C30)

    static let cardRadius: CGFloat = 16
    static let pageInset: CGFloat = 16
}

extension Color {
    /// A colour the user gave a category ("#4385be"); `nil` for other values.
    init?(stored: String?) {
        guard let stored, stored.hasPrefix("#"), stored.count == 7,
              let rgb = UInt32(stored.dropFirst(), radix: 16)
        else { return nil }
        self.init(light: rgb, dark: rgb)
    }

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

/// A slightly glassy card, after the web's Cupertino cards: a see-through
/// fill that takes a little of the page's tone, a rim brighter along the top,
/// rounder corners and a short shadow. Only the page's wash sits behind a
/// card, so it needs no blur. In dark the fill is nearly the card's own and
/// the rim a thin line, since light edges read much stronger on black.
struct GlassCardSurface: ViewModifier {
    static let radius: CGFloat = 26
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: Self.radius, style: .continuous)
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                shape
                    .fill(dark ? Theme.card.opacity(0.9) : .white.opacity(0.72))
                    .shadow(color: .black.opacity(dark ? 0.3 : 0.04), radius: 1, y: 1)
                    .shadow(color: .black.opacity(dark ? 0.4 : 0.08), radius: 10, y: 6)
            }
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: dark
                            ? [.white.opacity(0.12), .white.opacity(0.04)]
                            : [.white, .white.opacity(0.45)],
                        startPoint: .top, endPoint: .bottom
                    ),
                    lineWidth: dark ? 0.5 : 1
                )
            }
    }
}

private struct DashboardCardSurface: ViewModifier {
    @Environment(\.horizontalSizeClass) private var sizeClass
    let sides: Bool

    func body(content: Content) -> some View {
        content
            .padding(sides ? .horizontal : .all, sizeClass == .compact ? 12 : 16)
            .card(padding: 0)
    }
}

extension View {
    func card(padding: CGFloat = 16) -> some View {
        modifier(CardSurface(padding: padding))
    }

    func glassCard() -> some View {
        modifier(GlassCardSurface())
    }

    /// A dashboard card: 12 points inside on a phone, 16 elsewhere, as on the
    /// web. `sides` pads only the sides, for a card whose rows pad themselves.
    func dashboardCard(sides: Bool = false) -> some View {
        modifier(DashboardCardSurface(sides: sides))
    }

    /// Lists and forms on the Signature page instead of the grouped grey.
    func signaturePage() -> some View {
        scrollContentBackground(.hidden)
            .background(PageBackground())
    }
}

/// The small uppercase label above a figure ("TOTAL VALUE · 3M").
struct Eyebrow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(verbatim: text)
            .textCase(.uppercase)
            .font(Theme.text2XS.weight(.semibold))
            .tracking(1.2)
            .foregroundStyle(Theme.mutedForeground.opacity(0.85))
            .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
    }
}

/// The title of a list's section. The Mac draws its own at 11 points.
struct ListSectionTitle: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(verbatim: text)
            #if os(macOS)
            .font(Theme.textSM.weight(.medium))
            #endif
    }
}

/// A row whose items go on to the next line when they run out of room, as a
/// larger text size makes them.
struct WrappingRow: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 2

    private struct Line {
        var items: [(index: Int, size: CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func lines(_ subviews: Subviews, width: CGFloat) -> [Line] {
        var lines = [Line()]
        for index in subviews.indices {
            var size = subviews[index].sizeThatFits(.unspecified)
            if size.width > width { size = subviews[index].sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            let start = lines[lines.count - 1].items.isEmpty ? 0 : lines[lines.count - 1].width + spacing
            if start > 0, start + size.width > width { lines.append(Line()) }
            let line = lines.count - 1
            lines[line].width = (lines[line].items.isEmpty ? 0 : lines[line].width + spacing) + size.width
            lines[line].height = max(lines[line].height, size.height)
            lines[line].items.append((index, size))
        }
        return lines
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lines = lines(subviews, width: proposal.width ?? .infinity)
        return CGSize(
            width: lines.map(\.width).max() ?? 0,
            height: lines.reduce(0) { $0 + $1.height } + lineSpacing * CGFloat(lines.count - 1)
        )
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for line in lines(subviews, width: bounds.width) {
            var x = bounds.minX
            for item in line.items {
                subviews[item.index].place(
                    at: CGPoint(x: x, y: y + (line.height - item.size.height) / 2),
                    proposal: ProposedViewSize(item.size)
                )
                x += item.size.width + spacing
            }
            y += line.height + lineSpacing
        }
    }
}

/// A dashboard card's title, with what sits at its trailing edge, or under it
/// where they don't fit on one line.
struct CardTitle<Trailing: View>: View {
    let text: String
    @ViewBuilder let trailing: () -> Trailing

    init(_ text: String, @ViewBuilder trailing: @escaping () -> Trailing = { EmptyView() }) {
        self.text = text
        self.trailing = trailing
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                title
                Spacer(minLength: 8)
                trailing()
            }
            VStack(alignment: .leading, spacing: 4) {
                title
                HStack(spacing: 8) { trailing() }.frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .frame(minHeight: 28)
    }

    private var title: some View {
        Text(verbatim: text)
            .font(Theme.textSM.weight(.semibold))
            .tracking(-0.3)
            .foregroundStyle(Theme.foreground)
            .lineLimit(1)
            .accessibilityAddTraits(.isHeader)
    }
}

/// The thin line between a card's rows.
struct Hairline: View {
    var body: some View {
        Rectangle().fill(Theme.border).frame(height: 0.5)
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
            .font(Theme.textXL.weight(.bold))
            .tracking(-0.3)
            .foregroundStyle(Theme.foreground)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 12)
    }
}

/// How chips take their room (`animated-toggle-group.tsx`): stretched over
/// the row, as wide as their labels on a phone or on a wide page, or small
/// beside a card's title.
enum ChipFit {
    case fill, phone, wide, small

    fileprivate var inset: CGFloat {
        switch self {
        case .fill: 4
        case .phone: 7
        case .wide: 14
        case .small: 10
        }
    }

    fileprivate var spacing: CGFloat { self == .phone ? 1 : 2 }
}

/// Pill chips with a glass thumb on the selected one, as the web's
/// segmented controls and period selector draw them.
struct ChipPicker<Value: Hashable>: View {
    let options: [(value: Value, label: String)]
    @Binding var selection: Value
    var fit: ChipFit = .fill
    /// A chip's name for VoiceOver and the large content viewer, where its
    /// label is an abbreviation.
    var spoken: ((Value) -> String)?
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var thumb

    var body: some View {
        HStack(spacing: fit.spacing) {
            ForEach(options, id: \.value) { option in
                let selected = option.value == selection
                Button {
                    withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { selection = option.value }
                } label: {
                    Text(verbatim: option.label)
                        .font((fit == .small ? Theme.text2XS : Theme.textXS).weight(.medium))
                        .monospacedDigit()
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .foregroundStyle(
                            selected ? Theme.foreground
                                : fit == .small ? Theme.mutedForeground : Theme.foreground.opacity(0.9)
                        )
                        .padding(.horizontal, fit.inset)
                        .frame(minWidth: fit == .small ? nil : 32, maxWidth: fit == .fill ? .infinity : nil)
                        .frame(height: fit == .small ? 22 : 32)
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
                .accessibilityLabel(Text(verbatim: spoken?(option.value) ?? option.label))
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityShowsLargeContentViewer { Text(verbatim: spoken?(option.value) ?? option.label) }
            }
        }
        // Nine chips share one row: past this size they would not fit.
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
        .sensoryFeedback(.selection, trigger: selection)
    }
}
