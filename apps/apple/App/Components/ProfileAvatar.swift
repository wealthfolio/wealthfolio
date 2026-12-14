import ImageIO
import SwiftUI

/// A profile's picture in a circle (`profile-avatar.tsx`): the web app's
/// artwork, whose eyes are drawn here so they can look around and blink.
struct ProfileAvatar: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let id: String
    let size: CGFloat
    var animated = true
    @State private var image: CGImage?
    @State private var gaze = Gaze.ahead
    @State private var isBlinking = false
    @State private var leansRight = false

    private var moves: Bool { animated && !reduceMotion }

    var body: some View {
        Group {
            if let avatar = Avatar.byId[id] {
                artwork(avatar)
                    .task(id: avatar.id) { image = await AvatarImages.shared.image(for: avatar) }
                    .task(id: moves) { await blink(pixel: avatar.isPixel) }
                    .task(id: moves) { await lookAround(pixel: avatar.isPixel) }
            } else {
                PhIcon("ph-profile", size: size * 0.6)
                    .foregroundStyle(Theme.mutedForeground)
                    .frame(width: size, height: size)
                    .background(Theme.muted)
            }
        }
        .clipShape(Circle())
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private func artwork(_ avatar: Avatar) -> some View {
        let picture = ZStack(alignment: .topLeading) {
            if let image {
                Image(decorative: image, scale: 1)
                    .resizable()
                    .interpolation(.high)
                AvatarEyes(eyes: avatar.eyes, size: size, gaze: gaze, isBlinking: isBlinking)
            }
        }
        .frame(width: size, height: size)

        if let sculpture = avatar.sculpture {
            // Under 40 points the lean is less than half a point.
            let leans = moves && size >= 40
            picture
                .rotationEffect(.degrees(leans ? (leansRight ? 1.5 : -1.5) : 0))
                .offset(
                    x: size * sculpture.offset.width / 100,
                    y: size * (sculpture.offset.height + (leans ? (leansRight ? -1 : 1) : 0)) / 100
                )
                .scaleEffect(0.9)
                .frame(width: size, height: size)
                .background(Color(light: sculpture.color, dark: sculpture.color))
                .onAppear {
                    guard leans else { return }
                    withAnimation(.easeInOut(duration: 3.5).repeatForever(autoreverses: true)) { leansRight = true }
                }
        } else {
            picture
        }
    }

    // The web's keyframes. Between two moves nothing is redrawn.

    private func blink(pixel: Bool) async {
        isBlinking = false
        guard moves else { return }
        let lid = pixel ? nil : Animation.easeInOut(duration: 0.13)
        do {
            while true {
                try await Task.sleep(for: .seconds(1.07))
                withAnimation(lid) { isBlinking = true }
                try await Task.sleep(for: .seconds(0.13))
                withAnimation(lid) { isBlinking = false }
                try await Task.sleep(for: .seconds(5.5))
            }
        } catch {}
    }

    private func lookAround(pixel: Bool) async {
        gaze = .ahead
        guard moves else { return }
        do {
            while true {
                for (wait, next, duration) in Gaze.round {
                    try await Task.sleep(for: .seconds(wait))
                    withAnimation(pixel ? nil : .easeInOut(duration: duration)) { gaze = next }
                }
            }
        } catch {}
    }
}

extension ProfileAvatar {
    /// In its moulded rim (`.profile-lock-avatar`), which adds to its size.
    /// The sidebar's is thin and casts no shadow.
    func rimmed(_ width: CGFloat, castsShadow: Bool = true) -> some View {
        overlay {
            Circle()
                .fill(LinearGradient(
                    stops: [
                        .init(color: .white.opacity(0.2), location: 0),
                        .init(color: .clear, location: 0.45),
                        .init(color: .black.opacity(0.04), location: 1),
                    ],
                    startPoint: .topLeading,
                    endPoint: .bottomTrailing
                ))
        }
        .padding(width)
        .background {
            let depth: CGFloat = castsShadow ? 2 : 1
            Circle()
                .fill(
                    Theme.avatarRim
                        .shadow(.inner(color: Theme.avatarRimLight, radius: depth / 2, y: depth))
                        .shadow(.inner(color: Theme.avatarRimShade, radius: depth / 2, y: -depth))
                )
                .shadow(color: castsShadow ? Theme.avatarShadow : .clear, radius: 5, y: 5)
        }
    }
}

private extension Avatar {
    var isPixel: Bool {
        if case .pixel = eyes { true } else { false }
    }
}

enum Gaze {
    case ahead, left, right

    /// Where the eyes go next: after how long, and how long they take.
    static let round: [(wait: Double, next: Gaze, duration: Double)] = [
        (0.3, .left, 0.5), (2.1, .right, 2.2), (3.7, .ahead, 1.9), (1.9, .ahead, 0),
    ]
}

/// Both eyes, at their places over the artwork.
private struct AvatarEyes: View {
    let eyes: Avatar.Eyes
    let size: CGFloat
    let gaze: Gaze
    let isBlinking: Bool

    var body: some View {
        ZStack {
            switch eyes {
            case .line(let points):
                ForEach(points.indices, id: \.self) { index in
                    lineEye.position(point(points[index].x, points[index].y))
                }
            case .round(let style, let tilt, let eyes):
                ForEach(eyes.indices, id: \.self) { index in
                    let eye = eyes[index]
                    RoundEye(
                        style: style,
                        size: CGSize(width: size * eye.width / 100, height: size * eye.height / 100),
                        gaze: gaze
                    )
                    .scaleEffect(y: isBlinking ? 0.08 : 1)
                    .rotationEffect(.degrees(tilt))
                    .position(point(eye.x, eye.y))
                }
            case .pixel(let color, let points):
                ForEach(points.indices, id: \.self) { index in
                    pixelEye(Color(light: color, dark: color)).position(point(points[index].x, points[index].y))
                }
            }
        }
        .frame(width: size, height: size)
    }

    private func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        CGPoint(x: size * x / 100, y: size * y / 100)
    }

    /// An eyelid's arc over a tall pupil, on the portrait's 363 × 444 tile.
    private var lineEye: some View {
        let x = size / 363, y = size / 444
        let ink = Color(light: 0x242322, dark: 0x242322)
        return ZStack {
            Path { path in
                path.move(to: CGPoint(x: 0, y: 17 * y))
                path.addQuadCurve(to: CGPoint(x: 32 * x, y: 17 * y), control: CGPoint(x: 16 * x, y: 0))
            }
            .stroke(ink, style: StrokeStyle(lineWidth: 4 * x, lineCap: .round))
            Ellipse()
                .fill(ink)
                .frame(width: 13 * x, height: 20 * y)
                .offset(x: (gaze == .ahead ? 0 : gaze == .left ? 3 : -3) * x, y: (gaze == .left ? 2 : 3) * y)
        }
        .frame(width: 32 * x, height: 34 * y)
        .scaleEffect(y: isBlinking ? 0.08 : 1)
    }

    private func pixelEye(_ color: Color) -> some View {
        let width = size * 0.06, height = size * 0.09
        return Path { path in
            path.addRect(CGRect(x: width * 0.25, y: 0, width: width * 0.5, height: height))
            path.addRect(CGRect(x: 0, y: height * 0.2, width: width, height: height * 0.6))
        }
        .fill(color)
        .overlay(alignment: .topLeading) {
            Rectangle()
                .fill(.white.opacity(0.69))
                .frame(width: width * 0.25, height: height * 0.2)
                .offset(x: width * 0.25, y: height * 0.2)
        }
        .frame(width: width, height: height)
        .scaleEffect(y: isBlinking ? 0.2 : 1)
        .offset(x: gaze == .ahead ? 0 : gaze == .left ? -width / 3 : width / 3)
    }
}

/// A moulded or sketched eye: a pale ball and a pupil that moves in it.
private struct RoundEye: View {
    let style: Avatar.EyeStyle
    let size: CGSize
    let gaze: Gaze

    private struct Look {
        var ball: (UInt32, UInt32)
        var pupil: (UInt32, UInt32) = (0x41434A, 0x171A24)
        var pupilBox = CGRect(x: 0.28, y: 0.21, width: 0.47, height: 0.6)
    }

    private var look: Look {
        switch style {
        case .ivory: Look(ball: (0xFFF3DC, 0xE0C9A6))
        case .violet: Look(ball: (0xFFFAFD, 0xD4C9E0))
        case .lamp: Look(ball: (0xFFE6A2, 0xFFE6A2), pupil: (0x574325, 0x574325))
        case .honey: Look(ball: (0xFFF2D1, 0xEDCA75))
        case .sketch:
            Look(
                ball: (0xF9ECD3, 0xF9ECD3),
                pupil: (0x493A2E, 0x493A2E),
                pupilBox: CGRect(x: 0.28, y: 0.03, width: 0.43, height: 0.9)
            )
        }
    }

    var body: some View {
        let pupil = CGSize(width: size.width * look.pupilBox.width, height: size.height * look.pupilBox.height)
        Ellipse()
            .fill(shade(look.ball, reach: max(size.width, size.height)))
            .overlay(alignment: .topLeading) {
                Ellipse()
                    .fill(shade(look.pupil, reach: max(pupil.width, pupil.height)))
                    .overlay(alignment: .topLeading) {
                        if style == .violet {
                            Ellipse()
                                .fill(.white.opacity(0.87))
                                .frame(width: pupil.width * 0.25, height: pupil.height * 0.22)
                                .offset(x: pupil.width * 0.25, y: pupil.height * 0.15)
                        }
                    }
                    .frame(width: pupil.width, height: pupil.height)
                    .offset(
                        x: size.width * look.pupilBox.minX + pupil.width * (gaze == .ahead ? 0 : gaze == .left ? -0.32 : 0.34),
                        y: size.height * look.pupilBox.minY + pupil.height * (gaze == .ahead ? 0 : gaze == .left ? 0.04 : -0.08)
                    )
            }
            .clipShape(Ellipse())
            .overlay {
                if style == .sketch {
                    // The upper lid.
                    Ellipse()
                        .trim(from: 0.5, to: 1)
                        .stroke(Color(light: 0x49382C, dark: 0x49382C), lineWidth: max(0.5, size.width * 0.12))
                }
            }
            .shadow(
                color: style == .lamp ? Color(light: 0xF3AD3B, dark: 0xF3AD3B).opacity(0.6) : .clear,
                radius: size.width * 0.3
            )
            .frame(width: size.width, height: size.height)
    }

    private func shade(_ colors: (UInt32, UInt32), reach: CGFloat) -> RadialGradient {
        RadialGradient(
            colors: [Color(light: colors.0, dark: colors.0), Color(light: colors.1, dark: colors.1)],
            center: UnitPoint(x: 0.35, y: 0.25),
            startRadius: 0,
            endRadius: reach
        )
    }
}

/// Cuts avatars out of the bundled atlases, off the main thread. An atlas is
/// 1254 pixels square or more, so each avatar keeps only a copy of its tile.
private actor AvatarImages {
    static let shared = AvatarImages()

    private var images: [String: CGImage] = [:]
    /// The picker asks for one style after another, so the last atlases are enough.
    private let atlases = NSCache<NSString, CGImage>()

    init() {
        atlases.countLimit = 2
    }

    func image(for avatar: Avatar) -> CGImage? {
        if let image = images[avatar.id] { return image }
        guard let atlas = atlas(avatar.atlas) else { return nil }
        let side = 256
        guard let context = CGContext(
            data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }
        context.interpolationQuality = .high
        let full = CGRect(x: 0, y: 0, width: side, height: side)
        if let sculpture = avatar.sculpture {
            let scale = CGFloat(side) / 100
            context.saveGState()
            // A stray edge of the next sculpture.
            if sculpture.trimsFoot { context.clip(to: full.insetBy(dx: 0, dy: scale).offsetBy(dx: 0, dy: scale)) }
            draw(atlas, avatar.tile, in: full, context)
            context.restoreGState()
            if let faces = self.atlas(.faces) {
                let face = sculpture.face
                context.addEllipse(in: CGRect(
                    x: face.minX * scale, y: CGFloat(side) - face.maxY * scale,
                    width: face.width * scale, height: face.height * scale
                ))
                context.clip()
                draw(faces, avatar.tile, in: full, context)
            }
        } else {
            draw(atlas, avatar.tile, in: full, context)
        }
        let image = context.makeImage()
        images[avatar.id] = image
        return image
    }

    private func draw(_ atlas: CGImage, _ tile: CGRect, in rect: CGRect, _ context: CGContext) {
        if let part = atlas.cropping(to: tile) { context.draw(part, in: rect) }
    }

    private func atlas(_ name: Avatar.Atlas) -> CGImage? {
        if let atlas = atlases.object(forKey: name.rawValue as NSString) { return atlas }
        guard let url = Bundle.main.url(forResource: name.rawValue, withExtension: "png", subdirectory: "avatars"),
              let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let atlas = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else { return nil }
        atlases.setObject(atlas, forKey: name.rawValue as NSString)
        return atlas
    }
}
