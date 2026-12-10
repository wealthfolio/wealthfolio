import SwiftUI
import WealthfolioKit
#if canImport(UIKit)
import UIKit
private typealias PlatformImage = UIImage
#else
import AppKit
private typealias PlatformImage = NSImage
#endif

/// Bundled ticker logos (the web app's `public/ticker-logos`), looked up by
/// the web's filename rules. Misses are remembered so a scroll does no disk work.
@MainActor
private enum TickerLogoStore {
    private static var images: [String: PlatformImage] = [:]
    private static var misses: Set<String> = []

    static func image(symbol: String?, exchangeMic: String?, instrumentType: String?) -> Image? {
        let names = TickerLogo.filenames(symbol: symbol, exchangeMic: exchangeMic, instrumentType: instrumentType)
        let key = names.joined(separator: "|")
        guard !key.isEmpty, !misses.contains(key) else { return nil }
        if let image = images[key] { return Image(platform: image) }
        for name in names {
            let parts = name.split(separator: "/")
            let directory = (["ticker-logos"] + parts.dropLast().map(String.init)).joined(separator: "/")
            guard let file = parts.last,
                  let url = Bundle.main.url(forResource: String(file), withExtension: "png", subdirectory: directory),
                  let image = PlatformImage(contentsOfFile: url.path)
            else { continue }
            images[key] = image
            return Image(platform: image)
        }
        misses.insert(key)
        return nil
    }
}

private extension Image {
    init(platform image: PlatformImage) {
        #if canImport(UIKit)
        self.init(uiImage: image)
        #else
        self.init(nsImage: image)
        #endif
    }
}

/// A round ticker logo when one is bundled, otherwise `fallback`.
struct TickerAvatar<Fallback: View>: View {
    let symbol: String?
    var exchangeMic: String? = nil
    var instrumentType: String? = nil
    var size: CGFloat = 40
    @ViewBuilder let fallback: () -> Fallback

    var body: some View {
        if let logo = TickerLogoStore.image(symbol: symbol, exchangeMic: exchangeMic, instrumentType: instrumentType) {
            logo
                .resizable()
                .interpolation(.high)
                .scaledToFill()
                .frame(width: size, height: size)
                .background(Color.white)
                .clipShape(Circle())
                .overlay(Circle().strokeBorder(Theme.border, lineWidth: 0.5))
                .accessibilityHidden(true)
        } else {
            fallback()
        }
    }
}
