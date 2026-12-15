import SwiftUI
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

/// What every screen draws with: the active theme's colours and card, the
/// type scale in the chosen font, and the few values that are the app's own.
/// The names are the web's roles (`apps/frontend/src/themes/definitions`).
///
/// The values come from `ThemeStore`, so a view that reads one is drawn again
/// when the profile's theme, gain colours or font changes.
@MainActor
enum Theme {
    /// The active theme.
    static var tokens: ThemeTokens { ThemeStore.shared.tokens }

    // The web's type scale (`globals.css`). iPhone and iPad use the system style
    // nearest to each step, which follows the text size setting. The Mac's
    // styles of the same names are 2 to 4 points smaller, so it uses the web's
    // own sizes.
    #if os(macOS)
    static var text2XS: Font { .system(size: 11, design: fontDesign) }
    static var textXS: Font { .system(size: 12, design: fontDesign) }
    static var textNote: Font { .system(size: 12, design: fontDesign) }
    static var textSM: Font { .system(size: 14, design: fontDesign) }
    static var textCallout: Font { .system(size: 14, design: fontDesign) }
    static var textBase: Font { .system(size: 16, design: fontDesign) }
    static var textXL: Font { .system(size: 20, design: fontDesign) }
    static var text2XL: Font { .system(size: 24, design: fontDesign) }
    static var textDisplay: Font { .system(size: 32, design: fontDesign) }
    #else
    static var text2XS: Font { .system(.caption2, design: fontDesign) }
    static var textXS: Font { .system(.caption, design: fontDesign) }
    static var textNote: Font { .system(.footnote, design: fontDesign) }
    static var textSM: Font { .system(.subheadline, design: fontDesign) }
    static var textCallout: Font { .system(.callout, design: fontDesign) }
    static var textBase: Font { .system(.body, design: fontDesign) }
    static var textXL: Font { .system(.title3, design: fontDesign) }
    static var text2XL: Font { .system(.title2, design: fontDesign) }
    static var textDisplay: Font { .system(.title, design: fontDesign) }
    #endif

    /// The chosen font: Apple's sans, serif or monospaced.
    static var fontDesign: Font.Design { ThemeStore.shared.font.design }

    /// "Wealthfolio" beside the logo.
    static let wordmark = Font.system(size: 20, weight: .bold, design: .serif)

    static var pageTop: Color { tokens.pageTop }
    static var pageBottom: Color { tokens.pageBottom }
    static var card: Color { tokens.card }
    static var foreground: Color { tokens.foreground }
    static var mutedForeground: Color { tokens.mutedForeground }
    static var border: Color { tokens.border }
    static var secondary: Color { tokens.secondary }
    /// Under the pointer, or picked with the keyboard.
    static var accent: Color { tokens.accent }
    static var primary: Color { tokens.primary }
    static var primaryForeground: Color { tokens.primaryForeground }
    static var warning: Color { tokens.warning }
    /// Statuses and errors. Gains and losses take these hues, but which one
    /// follows the gain colours setting, so the two pairs stay apart.
    static var success: Color { tokens.success }
    static var destructive: Color { tokens.destructive }
    static var muted: Color { tokens.muted }
    static var info: Color { tokens.info }
    /// Tooltips and popovers, over cards.
    static var popover: Color { tokens.popover }

    /// A gain and a loss of a price or value (`--gain` and `--loss` in
    /// `globals.css`): green up, red up, or red up with blue down.
    static var gain: Color {
        ThemeStore.shared.gainColors == .greenUp ? tokens.success : tokens.destructive
    }

    static var loss: Color {
        switch ThemeStore.shared.gainColors {
        case .greenUp: tokens.destructive
        case .redUp: tokens.success
        case .redUpBlueDown: tokens.lossBlue
        }
    }

    /// The value chart and wash of each dashboard page. Investments turns to
    /// `loss` below zero.
    static var investments: Color { tokens.investments ?? gain }
    static var netWorth: Color { tokens.netWorth }
    static var spending: Color { tokens.spending }
    /// Spending's bars, top to bottom.
    static var spendingBar: [Color] { [tokens.spendingDeep.opacity(0.95), tokens.spendingMid.opacity(0.7)] }

    /// The chart palette, in order.
    static var chart: [Color] { tokens.chart }
    static var chart1: Color { tokens.chart[0] }
    static var chart2: Color { tokens.chart[1] }
    static var chart3: Color { tokens.chart[2] }
    static var chart4: Color { tokens.chart[3] }
    static var chart5: Color { tokens.chart[4] }
    static var chart6: Color { tokens.chart[5] }
    static var chart7: Color { tokens.chart[6] }
    static var chart8: Color { tokens.chart[7] }
    static var chart9: Color { tokens.chart[8] }
    static var chartStone: Color { tokens.chartStone }

    /// The segmented control's thumb.
    static var thumb: Color { tokens.thumb }

    static var cardRadius: CGFloat { tokens.cardRadius }
    nonisolated static let pageInset: CGFloat = 16

    // The app's own, the same in every theme.

    /// Money moved to savings in Spending's figures.
    static let saving = Color(light: 0x6B8E54, dark: 0x6B8E54)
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

/// A card, as the active theme draws it: filled, edged and shadowed as on the
/// web, or the native app's glass.
struct CardSurface: ViewModifier {
    var padding: CGFloat

    func body(content: Content) -> some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background { CardBackground() }
            .overlay { CardRim() }
    }
}

/// A card's fill and shadow.
///
/// Glass, after the web's Cupertino cards, is a see-through fill that takes a
/// little of the page's tone, with a short shadow. Only the page's wash sits
/// behind a card, so it needs no blur. In dark the fill is nearly the card's
/// own, since a pale pane reads much stronger on black.
private struct CardBackground: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let tokens = Theme.tokens
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: tokens.cardRadius, style: .continuous)
        switch tokens.cardSurface {
        case .glass:
            shape
                .fill(dark ? tokens.card.opacity(0.9) : .white.opacity(0.72))
                .shadow(color: .black.opacity(dark ? 0.3 : 0.04), radius: 1, y: 1)
                .shadow(color: .black.opacity(dark ? 0.4 : 0.08), radius: 10, y: 6)
        case .solid:
            // One filled shape under the card for each layer of its shadow.
            let shadows = dark ? tokens.cardShadowDark : tokens.cardShadow
            ZStack {
                ForEach(shadows.indices, id: \.self) { index in
                    shape.fill(tokens.card)
                        .shadow(color: shadows[index].color, radius: shadows[index].radius, y: shadows[index].y)
                }
                shape.fill(tokens.card)
            }
        }
    }
}

/// A card's edge: glass has a rim that is brighter along the top, a thin
/// line in dark; a solid card has the theme's border, if it has one.
private struct CardRim: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let tokens = Theme.tokens
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: tokens.cardRadius, style: .continuous)
        switch tokens.cardSurface {
        case .glass:
            shape.strokeBorder(
                LinearGradient(
                    colors: dark
                        ? [.white.opacity(0.12), .white.opacity(0.04)]
                        : [.white, .white.opacity(0.45)],
                    startPoint: .top, endPoint: .bottom
                ),
                lineWidth: dark ? 0.5 : 1
            )
        case .solid:
            if let border = tokens.cardBorder {
                shape.strokeBorder(border, lineWidth: 1)
            }
        }
    }
}

/// A panel set into a card, such as an open group's accounts: lighter than
/// the card in light and darker in dark, so lines inside it still show. Its
/// corners follow the card's, `margin` points in.
private struct CardWell: View {
    @Environment(\.colorScheme) private var colorScheme
    let margin: CGFloat

    var body: some View {
        let tokens = Theme.tokens
        let fill: Color = switch tokens.cardSurface {
        case .glass: colorScheme == .dark ? .black.opacity(0.25) : tokens.card.opacity(0.6)
        case .solid: tokens.pageTop.opacity(0.6)
        }
        RoundedRectangle(cornerRadius: max(0, tokens.cardRadius - margin), style: .continuous).fill(fill)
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

    /// A dashboard card: 12 points inside on a phone, 16 elsewhere, as on the
    /// web. `sides` pads only the sides, for a card whose rows pad themselves.
    func dashboardCard(sides: Bool = false) -> some View {
        modifier(DashboardCardSurface(sides: sides))
    }

    /// A panel set into a card, `margin` points from the card's edge.
    func cardWell(margin: CGFloat) -> some View {
        background { CardWell(margin: margin) }
    }

    /// A list's or form's rows on the theme's card, with its lines between
    /// them. Goes on the rows, or on a `Group` around them.
    func themeRows() -> some View {
        listRowBackground(Theme.card).listRowSeparatorTint(Theme.border)
    }

    /// Lists and forms on the theme's page instead of the grouped grey.
    func themePage() -> some View {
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
