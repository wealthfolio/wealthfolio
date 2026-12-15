import CoreText
import QuartzCore
import SwiftUI
import WealthfolioKit

/// A number whose digits roll to a new value, as the web's NumberFlow does.
///
/// The digits are Core Animation layers, so the system runs the roll and the
/// main thread does no work per frame. SwiftUI's own `numericText` transition
/// redraws on the main thread for every frame, which a page of rows cannot
/// afford. Until its value first changes the number is plain text, and costs
/// what plain text costs. After that a transparent `Text` under the layers
/// still gives the size, the baseline, an underline and the words VoiceOver
/// reads.
struct RollingNumber: View {
    let text: String
    /// Digits roll up when this grows and down when it shrinks.
    let value: Decimal?
    let color: Color

    /// What the number showed before its first change, which the layers start from.
    @State private var start: RollingFigure?
    @Environment(\.font) private var font
    @Environment(\.fontResolutionContext) private var fontContext
    @Environment(\.self) private var environment
    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let figure = RollingFigure(text: text, value: value.map { NSDecimalNumber(decimal: $0).doubleValue })
        return Group {
            if let start, !reduceMotion {
                ViewThatFits(in: .horizontal) {
                    Text(verbatim: text)
                        .foregroundStyle(.clear)
                        .fixedSize()
                        .overlay(alignment: .topLeading) {
                            RollingDigits(
                                start: start,
                                figure: figure,
                                look: GlyphLook(
                                    font: RollingDigitsLayer.monospacedDigits(
                                        (font ?? .body).resolve(in: fontContext).ctFont
                                    ),
                                    color: color.resolve(in: environment).cgColor,
                                    scale: displayScale
                                )
                            )
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                        }
                    // Too narrow for the whole number: plain text, which truncates.
                    Text(verbatim: text).foregroundStyle(color)
                }
            } else {
                Text(verbatim: text).foregroundStyle(color)
            }
        }
        .monospacedDigit()
        .onChange(of: figure) { old, _ in
            if start == nil { start = old }
        }
    }
}

/// A number as it reads, and the value that says which way it moved.
struct RollingFigure: Equatable {
    let text: String
    let value: Double?
}

/// What decides how a glyph is drawn.
struct GlyphLook: Hashable {
    let font: CTFont
    let color: CGColor
    let scale: CGFloat

    static func == (lhs: GlyphLook, rhs: GlyphLook) -> Bool {
        lhs.scale == rhs.scale && CFEqual(lhs.font, rhs.font) && CFEqual(lhs.color, rhs.color)
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(CFHash(font))
        hasher.combine(CFHash(color))
        hasher.combine(scale)
    }
}

private struct RollingDigits {
    let start: RollingFigure
    let figure: RollingFigure
    let look: GlyphLook

    /// The layers begin at the earlier figure, so the first update rolls from it.
    @MainActor func begin(_ layer: CALayer) {
        (layer as? RollingDigitsLayer)?.show(start, look: look, animated: false)
    }

    /// A layer outside a window drops its animations, so a view that has no
    /// window yet rolls when it gets one. SwiftUI turns animations off for a
    /// view's first update, but it is a change of value that brought this one in.
    @MainActor func update(_ view: RollingDigitsView, _ layer: CALayer?, _ transaction: Transaction) {
        let animated = view.window == nil || !transaction.disablesAnimations
        let show = { [figure, look] in
            guard let digits = layer as? RollingDigitsLayer else { return }
            digits.show(figure, look: look, animated: animated)
        }
        if view.window == nil {
            view.whenInWindow = show
        } else {
            view.whenInWindow = nil
            show()
        }
    }
}

#if os(macOS)
extension RollingDigits: NSViewRepresentable {
    func makeNSView(context: Context) -> RollingDigitsView {
        let view = RollingDigitsView()
        view.layer.map(begin)
        return view
    }

    func updateNSView(_ view: RollingDigitsView, context: Context) {
        update(view, view.layer, context.transaction)
    }
}

final class RollingDigitsView: NSView {
    var whenInWindow: (() -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// Top-left origin, as on iOS, so one layer class serves both.
    override var isFlipped: Bool { true }

    override func makeBackingLayer() -> CALayer { RollingDigitsLayer() }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        whenInWindow?()
        whenInWindow = nil
    }
}
#else
extension RollingDigits: UIViewRepresentable {
    func makeUIView(context: Context) -> RollingDigitsView {
        let view = RollingDigitsView()
        begin(view.layer)
        return view
    }

    func updateUIView(_ view: RollingDigitsView, context: Context) {
        update(view, view.layer, context.transaction)
    }
}

final class RollingDigitsView: UIView {
    var whenInWindow: (() -> Void)?

    override class var layerClass: AnyClass { RollingDigitsLayer.self }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        whenInWindow?()
        whenInWindow = nil
    }
}
#endif

/// Lays a number out as one layer per digit or run of other characters. A
/// digit is a window on a strip of the ten digits; rolling moves the strip.
final class RollingDigitsLayer: CALayer {
    private struct Slot {
        let piece: DigitRoll.Piece
        let layer: CALayer
        /// The strip of digits inside a digit's window.
        let strip: CALayer?
    }

    /// The pieces on screen, last first: a digit keeps its place from the
    /// trailing edge when the number gains or loses one.
    private var slots: [Slot] = []
    private var text = ""
    private var value: Double?
    private var look: GlyphLook?
    private var width: CGFloat = 0

    // NumberFlow's motion, quicker: a spring with no bounce for the roll, a shorter ease-out for fades.
    private static let rollDuration = 0.4
    private static let fadeDuration = 0.25

    static func monospacedDigits(_ font: CTFont) -> CTFont {
        let feature: [CFString: Any] = [
            kCTFontFeatureTypeIdentifierKey: kNumberSpacingType,
            kCTFontFeatureSelectorIdentifierKey: kMonospacedNumbersSelector,
        ]
        let descriptor = CTFontDescriptorCreateWithAttributes(
            [kCTFontFeatureSettingsAttribute: [feature]] as CFDictionary
        )
        return CTFontCreateCopyWithAttributes(font, 0, nil, descriptor)
    }

    @MainActor func show(_ figure: RollingFigure, look: GlyphLook, animated: Bool) {
        let (text, value) = (figure.text, figure.value)
        guard text != self.text || look != self.look else {
            self.value = value
            return
        }
        // A first value, or a new font or screen, is set in place.
        let rolls = animated && !self.text.isEmpty
            && self.look.map { $0.scale == look.scale && CFEqual($0.font, look.font) } == true
        let trend: Double = if let value, let old = self.value { value - old } else { 0 }
        let oldWidth = width
        self.text = text
        self.value = value
        self.look = look

        let metrics = GlyphImages.metrics(look)
        let (clean, pieces) = DigitRoll.pieces(of: text)
        let line = Self.line(clean, font: look.font)
        width = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        var next: [Slot] = []
        for (index, piece) in pieces.reversed().enumerated() {
            let start = CTLineGetOffsetForStringIndex(line, piece.range.lowerBound, nil)
            let end = CTLineGetOffsetForStringIndex(line, piece.range.upperBound, nil)
            // A layer sits on a whole pixel, or it draws blurred; the glyph inside is drawn
            // at the nearest quarter pixel, where text would put it.
            let quarters = Int((min(start, end) * look.scale * 4).rounded(.down))
            let phase = quarters & 3
            let origin = CGPoint(x: CGFloat(quarters >> 2) / look.scale - GlyphImages.padding, y: 0)
            let old = index < slots.count ? slots[index] : nil

            if let digit = piece.digit {
                let strip = GlyphImages.strip(look, phase: phase)
                let window: CALayer
                let wheel: CALayer
                if let old, let oldStrip = old.strip {
                    (window, wheel) = (old.layer, oldStrip)
                } else {
                    old.map { leave($0, shift: width - oldWidth, animated: rolls) }
                    (window, wheel) = (CALayer(), CALayer())
                    window.masksToBounds = true
                    window.anchorPoint = .zero
                    wheel.anchorPoint = .zero
                    window.addSublayer(wheel)
                    addSublayer(window)
                    if rolls { Self.fade(window, from: 0, to: 1) }
                }
                let size = Self.size(of: strip, at: look.scale)
                window.frame = CGRect(origin: origin, size: CGSize(width: size.width, height: metrics.rowHeight))
                wheel.bounds.size = size
                wheel.contents = strip
                wheel.contentsScale = look.scale
                Self.roll(wheel, in: window, to: digit, trend: trend, metrics: metrics, animated: rolls)
                next.append(Slot(piece: piece, layer: window, strip: wheel))
            } else {
                let image = GlyphImages.symbol(piece.text, look, phase: phase)
                let symbol: CALayer
                if let old, old.strip == nil, old.piece.text == piece.text {
                    symbol = old.layer
                } else {
                    old.map { leave($0, shift: width - oldWidth, animated: rolls) }
                    symbol = CALayer()
                    symbol.anchorPoint = .zero
                    addSublayer(symbol)
                    if rolls { Self.fade(symbol, from: 0, to: 1) }
                }
                symbol.contents = image
                symbol.contentsScale = look.scale
                symbol.frame = CGRect(origin: origin, size: Self.size(of: image, at: look.scale))
                next.append(Slot(piece: piece, layer: symbol, strip: nil))
            }
        }
        for old in slots.dropFirst(pieces.count) { leave(old, shift: width - oldWidth, animated: rolls) }
        slots = next
        CATransaction.commit()
    }

    private static func size(of image: CGImage?, at scale: CGFloat) -> CGSize {
        CGSize(width: CGFloat(image?.width ?? 0) / scale, height: CGFloat(image?.height ?? 0) / scale)
    }

    /// Where each character sits. The figure reads left to right in every language.
    private static func line(_ text: String, font: CTFont) -> CTLine {
        var direction = CTWritingDirection.leftToRight
        let paragraph = withUnsafePointer(to: &direction) { pointer in
            CTParagraphStyleCreate(
                [
                    CTParagraphStyleSetting(
                        spec: .baseWritingDirection, valueSize: MemoryLayout<CTWritingDirection>.size, value: pointer
                    )
                ], 1
            )
        }
        let attributes = [kCTFontAttributeName: font, kCTParagraphStyleAttributeName: paragraph] as CFDictionary
        return CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, text as CFString, attributes))
    }

    /// Moves a strip to `digit`, from wherever a roll under way has it. While it
    /// moves, digits fade at the window's top and bottom instead of being cut.
    private static func roll(
        _ strip: CALayer, in window: CALayer, to digit: Int, trend: Double, metrics: GlyphImages.Metrics, animated: Bool
    ) {
        let rowHeight = metrics.rowHeight
        let isRolling = strip.animation(forKey: "roll") != nil
        let shown = (isRolling ? strip.presentation()?.position.y : nil) ?? strip.position.y
        strip.position.y = -CGFloat(digit) * rowHeight
        guard animated else { return strip.removeAnimation(forKey: "roll") }

        let turn = DigitRoll.turn(from: -shown / rowHeight, to: digit, trend: trend)
        guard abs(turn.to - turn.from) > 0.001 else { return }
        let spring = CASpringAnimation(perceptualDuration: rollDuration, bounce: 0)
        spring.keyPath = "position.y"
        spring.fromValue = -turn.from * rowHeight
        spring.toValue = -turn.to * rowHeight
        spring.duration = spring.settlingDuration
        spring.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        if window.mask == nil { window.mask = edgeFade(metrics, size: window.bounds.size) }
        CATransaction.begin()
        CATransaction.setCompletionBlock {
            if strip.animation(forKey: "roll") == nil { window.mask = nil }
        }
        strip.add(spring, forKey: "roll")
        CATransaction.commit()
    }

    /// Clear at the top and bottom edges, solid over the digit at rest.
    private static func edgeFade(_ metrics: GlyphImages.Metrics, size: CGSize) -> CALayer {
        let fade = CAGradientLayer()
        fade.frame = CGRect(origin: .zero, size: size)
        let (clear, solid) = (CGColor(gray: 0, alpha: 0), CGColor(gray: 0, alpha: 1))
        fade.colors = [clear, solid, solid, clear]
        fade.locations = [0, metrics.inkTop / size.height, metrics.inkBottom / size.height, 1].map { NSNumber(value: $0) }
        return fade
    }

    private static func fade(_ layer: CALayer, from: Float, to: Float) {
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = to
        fade.duration = fadeDuration
        fade.timingFunction = CAMediaTimingFunction(name: .easeOut)
        layer.opacity = to
        layer.add(fade, forKey: "fade")
    }

    /// Takes a piece away. `shift` keeps it where it was from the trailing
    /// edge while it fades.
    private func leave(_ slot: Slot, shift: CGFloat, animated: Bool) {
        let layer = slot.layer
        guard animated else { return layer.removeFromSuperlayer() }
        layer.position.x += shift
        CATransaction.begin()
        CATransaction.setCompletionBlock { layer.removeFromSuperlayer() }
        Self.fade(layer, from: layer.presentation()?.opacity ?? 1, to: 0)
        CATransaction.commit()
    }
}

/// Glyphs drawn once per font, colour and screen scale, and shared by every
/// number that looks the same.
@MainActor private enum GlyphImages {
    struct Metrics {
        let ascent: CGFloat
        let rowHeight: CGFloat
        /// Where a digit's ink starts and ends in its row, with room for curves that overshoot.
        let inkTop: CGFloat
        let inkBottom: CGFloat
    }

    private struct Key: Hashable {
        let look: GlyphLook
        /// Empty for the strip of digits.
        let text: String
        /// Quarter pixels the glyphs sit to the right of the image's edge.
        let phase: Int
    }

    /// Room on each side for a glyph that leans out of its advance.
    static let padding: CGFloat = 1
    /// The ten digits twice, and a zero more, so a roll can pass 9 to 0 either way.
    private static let stripRows = 21
    private static var cache: [Key: CGImage] = [:]

    static func metrics(_ look: GlyphLook) -> Metrics {
        let ascent = CTFontGetAscent(look.font)
        let height = ascent + CTFontGetDescent(look.font) + CTFontGetLeading(look.font)
        let baseline = (ascent * look.scale).rounded(.up) / look.scale
        let rowHeight = (height * look.scale).rounded(.up) / look.scale
        let overshoot = max(0.5, CTFontGetSize(look.font) * 0.04)
        return Metrics(
            ascent: baseline,
            rowHeight: rowHeight,
            inkTop: max(0, baseline - CTFontGetCapHeight(look.font) - overshoot),
            inkBottom: min(rowHeight, baseline + overshoot)
        )
    }

    static func strip(_ look: GlyphLook, phase: Int) -> CGImage? {
        image(Key(look: look, text: "", phase: phase)) {
            let metrics = metrics(look)
            let digits = (0..<stripRows).map { line(String($0 % 10), look) }
            let width = digits.map { CGFloat(CTLineGetTypographicBounds($0, nil, nil, nil)) }.max() ?? 0
            return draw(look, width: width, rows: stripRows) { context, height in
                for (row, digit) in digits.enumerated() {
                    context.textPosition = CGPoint(
                        x: start(look, phase), y: height - CGFloat(row) * metrics.rowHeight - metrics.ascent
                    )
                    CTLineDraw(digit, context)
                }
            }
        }
    }

    static func symbol(_ text: String, _ look: GlyphLook, phase: Int) -> CGImage? {
        image(Key(look: look, text: text, phase: phase)) {
            let symbol = line(text, look)
            let width = CGFloat(CTLineGetTypographicBounds(symbol, nil, nil, nil))
            return draw(look, width: width, rows: 1) { context, height in
                context.textPosition = CGPoint(x: start(look, phase), y: height - metrics(look).ascent)
                CTLineDraw(symbol, context)
            }
        }
    }

    private static func start(_ look: GlyphLook, _ phase: Int) -> CGFloat {
        padding + CGFloat(phase) / (4 * look.scale)
    }

    private static func image(_ key: Key, make: () -> CGImage?) -> CGImage? {
        if let image = cache[key] { return image }
        // A handful of fonts and colours in practice; start over rather than grow without end.
        if cache.count > 256 { cache.removeAll() }
        let image = make()
        cache[key] = image
        return image
    }

    private static func line(_ text: String, _ look: GlyphLook) -> CTLine {
        let attributes = [kCTFontAttributeName: look.font, kCTForegroundColorAttributeName: look.color] as CFDictionary
        return CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, text as CFString, attributes))
    }

    private static func draw(
        _ look: GlyphLook, width: CGFloat, rows: Int, _ body: (CGContext, CGFloat) -> Void
    ) -> CGImage? {
        let height = metrics(look).rowHeight * CGFloat(rows)
        guard
            let context = CGContext(
                data: nil,
                width: Int(((width + padding * 2) * look.scale).rounded(.up)),
                height: Int((height * look.scale).rounded()),
                bitsPerComponent: 8,
                bytesPerRow: 0,
                space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
            )
        else { return nil }
        context.scaleBy(x: look.scale, y: look.scale)
        context.setShouldSubpixelPositionFonts(true)
        body(context, height)
        return context.makeImage()
    }
}
