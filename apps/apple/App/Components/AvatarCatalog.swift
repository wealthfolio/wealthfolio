import CoreGraphics

/// The profile avatars (`features/profiles/avatar-catalog.ts`): where each one
/// sits in the web app's artwork, and the eyes drawn over it. Tiles are in the
/// atlas's pixels; eyes, faces and offsets are percentages of the avatar.
struct Avatar: Identifiable {
    enum Atlas: String {
        case line = "line-portraits-animated"
        case sketch = "sketch-animated-atlas"
        case pixel = "pixel-animated-atlas"
        case clay = "clay-animated-atlas"
        case vintage = "creatures-vintage-atlas"
        case personas = "personas-animated-atlas"
        case abstract = "abstract-sculptures"
        /// The sculptures' faces without their eyes, laid over `abstract`.
        case faces = "abstract-sculptures-face-patches"
    }

    /// An eye's centre and size.
    struct Eye {
        let x, y, width, height: CGFloat

        init(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) {
            self.x = x
            self.y = y
            self.width = width
            self.height = height
        }
    }

    enum EyeStyle {
        case ivory, violet, lamp, honey, sketch
    }

    enum Eyes {
        case line([CGPoint])
        case round(EyeStyle, tilt: Double, [Eye])
        case pixel(UInt32, [CGPoint])
    }

    /// A figure cut out on its own colour, leaning a little to and fro.
    struct Sculpture {
        let color: UInt32
        let face: CGRect
        let offset: CGSize
        let trimsFoot: Bool

        init(_ color: UInt32, face: CGRect, offset: CGSize, trimsFoot: Bool) {
            self.color = color
            self.face = face
            self.offset = offset
            self.trimsFoot = trimsFoot
        }
    }

    struct Group: Identifiable {
        /// The style's translation key under `profiles`.
        let name: String
        let avatars: [Avatar]
        var id: String { name }
    }

    let id: String
    let atlas: Atlas
    let tile: CGRect
    let eyes: Eyes
    let sculpture: Sculpture?

    init(_ id: String, _ atlas: Atlas, tile: CGRect, eyes: Eyes, sculpture: Sculpture? = nil) {
        self.id = id
        self.atlas = atlas
        self.tile = tile
        self.eyes = eyes
        self.sculpture = sculpture
    }

    /// The avatar of a profile that never chose one.
    static let defaultId = "default"

    static let byId = Dictionary(uniqueKeysWithValues: groups.flatMap(\.avatars).map { ($0.id, $0) })

    static let groups: [Group] = [
        .init(name: "avatarSketch", avatars: [
            .init("sketch-storyteller-animated", .vintage, tile: CGRect(x: 0, y: 427.01, width: 443.5, height: 459.99), eyes: .round(.sketch, tilt: -22, [.init(43.5, 40.9, 10, 8.5), .init(61.6, 32, 9.5, 8.5)])),
            .init("sketch-thinker-animated", .vintage, tile: CGRect(x: 443.5, y: 427.01, width: 443.5, height: 459.99), eyes: .round(.sketch, tilt: -22, [.init(50.6, 40, 10, 8.5), .init(70, 32.8, 9.5, 8.5)])),
            .init("sketch-wanderer-animated", .vintage, tile: CGRect(x: 887, y: 427.01, width: 443.5, height: 459.99), eyes: .round(.sketch, tilt: -22, [.init(46.8, 40, 10, 8.5), .init(67.9, 32.4, 9.5, 8.5)])),
            .init("sketch-producer-animated", .vintage, tile: CGRect(x: 1330.5, y: 427.01, width: 443.5, height: 459.99), eyes: .round(.sketch, tilt: -22, [.init(48.8, 40.7, 10, 8.5), .init(66.9, 34.1, 9.5, 8.5)])),
            .init("sketch-glasses-animated", .sketch, tile: CGRect(x: 0, y: 313.5, width: 313.5, height: 313.5), eyes: .round(.sketch, tilt: -20, [.init(44.7, 42.6, 9.2, 6.8), .init(65.4, 35.2, 7.8, 6.8)])),
            .init("sketch-curls-animated", .sketch, tile: CGRect(x: 313.5, y: 313.5, width: 313.5, height: 313.5), eyes: .round(.sketch, tilt: -22, [.init(41.9, 42.6, 10, 7), .init(61.4, 34, 8.6, 6.8)])),
            .init("sketch-beanie-animated", .sketch, tile: CGRect(x: 627, y: 313.5, width: 313.5, height: 313.5), eyes: .round(.sketch, tilt: -18, [.init(44.3, 35.6, 9, 5.8), .init(63.8, 30.5, 8.2, 5.6)])),
            .init("sketch-scarf-animated", .sketch, tile: CGRect(x: 940.5, y: 313.5, width: 313.5, height: 313.5), eyes: .round(.sketch, tilt: -20, [.init(47.7, 42.6, 10, 7), .init(65.2, 35.9, 7.8, 6.8)])),
        ]),
        .init(name: "avatarLine", avatars: [
            .init("line-curls-animated", .line, tile: CGRect(x: 19, y: 51, width: 363, height: 444), eyes: .line([.init(x: 38.29, y: 48.87), .init(x: 63.36, y: 47.07)])),
            .init("line-wave-animated", .line, tile: CGRect(x: 397, y: 51, width: 363, height: 444), eyes: .line([.init(x: 38.02, y: 45.5), .init(x: 61.43, y: 41.89)])),
            .init("line-bob-animated", .line, tile: CGRect(x: 777, y: 51, width: 363, height: 444), eyes: .line([.init(x: 36.36, y: 50.68), .init(x: 63.36, y: 46.85)])),
            .init("line-silver-animated", .line, tile: CGRect(x: 1157, y: 51, width: 363, height: 444), eyes: .line([.init(x: 37.74, y: 46.62), .init(x: 62.81, y: 48.2)])),
            .init("line-bun-animated", .line, tile: CGRect(x: 19, y: 516, width: 363, height: 444), eyes: .line([.init(x: 38.29, y: 54.28), .init(x: 63.64, y: 50.23)])),
            .init("line-beard-animated", .line, tile: CGRect(x: 397, y: 516, width: 363, height: 444), eyes: .line([.init(x: 37.47, y: 42.79), .init(x: 61.98, y: 39.86)])),
            .init("line-wisps-animated", .line, tile: CGRect(x: 777, y: 516, width: 363, height: 444), eyes: .line([.init(x: 37.19, y: 43.02), .init(x: 63.09, y: 43.92)])),
            .init("line-freckles-animated", .line, tile: CGRect(x: 1157, y: 516, width: 363, height: 444), eyes: .line([.init(x: 38.57, y: 49.77), .init(x: 62.81, y: 44.82)])),
        ]),
        .init(name: "avatarPixel", avatars: [
            .init("pixel-wizard-animated", .personas, tile: CGRect(x: 0, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x352C2C, [.init(x: 38, y: 45.6), .init(x: 60.6, y: 45.6)])),
            .init("pixel-inventor-animated", .personas, tile: CGRect(x: 313.5, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x352C2C, [.init(x: 39.7, y: 44.3), .init(x: 62.7, y: 44.3)])),
            .init("pixel-courier-animated", .personas, tile: CGRect(x: 627, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x352C2C, [.init(x: 38.3, y: 43.7), .init(x: 61.6, y: 43.7)])),
            .init("pixel-musician-animated", .personas, tile: CGRect(x: 940.5, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x352C2C, [.init(x: 41.9, y: 42.4), .init(x: 60.8, y: 41.8)])),
            .init("pixel-explorer-animated", .pixel, tile: CGRect(x: 0, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0xBBFFF1, [.init(x: 47.8, y: 44.3), .init(x: 65.7, y: 44.3)])),
            .init("pixel-fox-animated", .pixel, tile: CGRect(x: 313.5, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x352522, [.init(x: 36.5, y: 48.2), .init(x: 63.3, y: 47.8)])),
            .init("pixel-ghost-animated", .pixel, tile: CGRect(x: 627, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x482578, [.init(x: 42.1, y: 40.2), .init(x: 60, y: 38.6)])),
            .init("pixel-sprite-animated", .pixel, tile: CGRect(x: 940.5, y: 627, width: 313.5, height: 313.5), eyes: .pixel(0x382D25, [.init(x: 40, y: 46.9), .init(x: 58.9, y: 47.2)])),
        ]),
        .init(name: "avatar3d", avatars: [
            .init("clay-artist-animated", .vintage, tile: CGRect(x: 0, y: 0, width: 443.5, height: 427), eyes: .round(.ivory, tilt: 0, [.init(42.8, 47.3, 11, 14), .init(63.1, 47.3, 11, 14)])),
            .init("clay-traveler-animated", .vintage, tile: CGRect(x: 443.5, y: 0, width: 443.5, height: 427), eyes: .round(.ivory, tilt: 0, [.init(40.5, 41, 10, 13), .init(60.1, 41, 10, 13)])),
            .init("clay-maker-animated", .vintage, tile: CGRect(x: 887, y: 0, width: 443.5, height: 427), eyes: .round(.ivory, tilt: 0, [.init(41.9, 45.7, 10, 13), .init(60, 45.7, 10, 13)])),
            .init("clay-sailor-animated", .vintage, tile: CGRect(x: 1330.5, y: 0, width: 443.5, height: 427), eyes: .round(.ivory, tilt: -10, [.init(37.2, 46.8, 9, 12), .init(54, 44.5, 9, 12)])),
            .init("clay-pebble-animated", .clay, tile: CGRect(x: 0, y: 0, width: 313.5, height: 313.5), eyes: .round(.ivory, tilt: -18, [.init(44.7, 46.9, 7.6, 10), .init(70.5, 40.5, 7.6, 10)])),
            .init("clay-fluff-animated", .clay, tile: CGRect(x: 313.5, y: 0, width: 313.5, height: 313.5), eyes: .round(.violet, tilt: 8, [.init(40.5, 42, 12, 16), .init(65, 43, 12, 16)])),
            .init("clay-bot-animated", .clay, tile: CGRect(x: 627, y: 0, width: 313.5, height: 313.5), eyes: .round(.lamp, tilt: 8, [.init(36.7, 40.2, 8.5, 10), .init(58.1, 43.7, 8.5, 10)])),
            .init("clay-sun-animated", .clay, tile: CGRect(x: 940.5, y: 0, width: 313.5, height: 313.5), eyes: .round(.honey, tilt: -18, [.init(43.5, 47.5, 7.2, 10), .init(66.5, 42.4, 7.2, 10)])),
        ]),
        .init(name: "avatarAbstract", avatars: [
            .init("abstract-architect-animated", .personas, tile: CGRect(x: 0, y: 940.5, width: 313.5, height: 313.5), eyes: .round(.ivory, tilt: 0, [.init(39.9, 42.3, 10, 13), .init(61.6, 42.3, 10, 13)])),
            .init("abstract-dancer-animated", .personas, tile: CGRect(x: 313.5, y: 940.5, width: 313.5, height: 313.5), eyes: .round(.ivory, tilt: 0, [.init(38.8, 39.7, 10, 12), .init(61.1, 39.7, 10, 12)])),
            .init("abstract-explorer-animated", .personas, tile: CGRect(x: 627, y: 940.5, width: 313.5, height: 313.5), eyes: .round(.ivory, tilt: 0, [.init(38.3, 39.4, 10, 12), .init(60.9, 39.4, 10, 12)])),
            .init("abstract-dreamer-animated", .personas, tile: CGRect(x: 940.5, y: 940.5, width: 313.5, height: 313.5), eyes: .round(.ivory, tilt: 0, [.init(47.7, 42.3, 9, 11), .init(65.6, 42.3, 9, 11)])),
            .init("abstract-lantern", .abstract, tile: CGRect(x: 0, y: 0, width: 627, height: 627), eyes: .round(.ivory, tilt: -20, [.init(57.3, 40.8, 8.3, 11.8), .init(68.6, 36.4, 8, 11.8)]), sculpture: .init(0xF0B5A5, face: CGRect(x: 49.5, y: 29, width: 27, height: 20), offset: CGSize(width: -6, height: -2.5), trimsFoot: true)),
            .init("abstract-comet", .abstract, tile: CGRect(x: 0, y: 627, width: 627, height: 627), eyes: .round(.ivory, tilt: -20, [.init(62.5, 36.8, 6.5, 9), .init(70, 33.7, 6.5, 9)]), sculpture: .init(0xAFCBE4, face: CGRect(x: 55.7, y: 27.1, width: 21, height: 17), offset: CGSize(width: -6.7, height: 4.5), trimsFoot: false)),
            .init("abstract-duet", .abstract, tile: CGRect(x: 627, y: 0, width: 627, height: 627), eyes: .round(.ivory, tilt: -20, [.init(48.5, 53.5, 7.6, 9.8), .init(61.5, 50.3, 7.6, 9.8)]), sculpture: .init(0xCBB7E4, face: CGRect(x: 41.8, y: 43.8, width: 25.4, height: 16), offset: CGSize(width: 3.3, height: -2.8), trimsFoot: true)),
            .init("abstract-mobile", .abstract, tile: CGRect(x: 627, y: 627, width: 627, height: 627), eyes: .round(.ivory, tilt: -20, [.init(45.5, 29.4, 8.3, 11.2), .init(56.6, 25.8, 8.3, 11.2)]), sculpture: .init(0xC3D1A4, face: CGRect(x: 37.9, y: 18.1, width: 25.6, height: 19), offset: CGSize(width: -0.9, height: 5.1), trimsFoot: false)),
        ]),
    ]
}
