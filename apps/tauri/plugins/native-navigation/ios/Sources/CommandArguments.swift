import Tauri
import UIKit

// What the web app sends. The same shapes are typed in
// `apps/frontend/src/adapters/types.ts`; colours are #rrggbbaa, icons base64 PNGs at 3x.

struct ListenArgs: Decodable {
  let onEvent: Channel
}

struct TabBarArgs: Decodable {
  let tabs: [TabArgs]
  let selectedId: String?
  let rtl: Bool
  let dark: Bool
  /// The colour of the icons.
  let tint: String?
}

struct TabArgs: Decodable {
  let id: String
  /// Read by VoiceOver: the bar shows icons only.
  let title: String
  /// Drawn black, for the bar to tint.
  let icon: String?
  /// Opens something over the page instead of being a destination, so it is never
  /// left selected by a tap.
  let isAction: Bool
}

struct SelectTabArgs: Decodable {
  let id: String?
}

struct SetTabBarHiddenArgs: Decodable {
  let hidden: Bool
}

struct PresentSheetArgs: Decodable {
  /// Names the sheet in later commands.
  let sheetId: String
  let title: String
  let closeLabel: String
  let content: SheetContentArgs
  let search: SheetSearchArgs?
  /// A chevron at the end of each row, for rows that open a page.
  let showsChevrons: Bool
  let rtl: Bool
  let dark: Bool
  /// The app's text size, as a multiple of the default.
  let textScale: CGFloat
  /// The style of the app's font: "sans", "serif" or "mono".
  let fontStyle: String
  let colors: SheetColorsArgs
}

struct UpdateSheetArgs: Decodable {
  let sheetId: String
  let content: SheetContentArgs
}

struct DismissSheetArgs: Decodable {
  let sheetId: String
}

struct FollowPullArgs: Decodable {
  /// Where the touch went down in the web view.
  let x: Double
  let y: Double
  /// The top of the space that the pull opens: below what stays in place above it, such
  /// as a header.
  let top: Double
  let dark: Bool
  /// Read by VoiceOver when the refresh starts.
  let label: String
  /// Whether to vibrate once the page is pulled far enough.
  let vibrates: Bool
}

struct SheetContentArgs: Decodable {
  let sections: [SheetSectionArgs]
  /// The rows' icons by key, so that rows with the same icon share one image.
  let icons: [String: String]
}

struct SheetSectionArgs: Decodable {
  let title: String?
  let rows: [SheetRowArgs]
}

struct SheetRowArgs: Decodable {
  let id: String
  let title: String
  let subtitle: String?
  let iconKey: String?
  /// The icon keeps its own colours, in a circle; others are tinted with the text.
  let isAvatar: Bool
  /// A dot on the icon: "warning" or "error".
  let badge: String?
  /// The current destination.
  let isActive: Bool
  let isDisabled: Bool
  /// Replaces the title and subtitle for VoiceOver.
  let accessibilityLabel: String?
}

struct SheetSearchArgs: Decodable {
  let placeholder: String
  /// Shown when no row is left.
  let emptyText: String
}

struct SheetColorsArgs: Decodable {
  let text: String?
  let mutedText: String?
  let background: String?
  let activeText: String?
  let separator: String?
  let warning: String?
  let error: String?
}

extension Channel {
  /// Sends an event of this type to the web app.
  func sendEvent(_ type: String, _ fields: JsonObject = [:]) {
    var event = fields
    event["type"] = type
    send(event)
  }
}

extension UIColor {
  /// A colour from #rrggbbaa.
  convenience init?(hexRGBA: String) {
    let hex = hexRGBA.hasPrefix("#") ? String(hexRGBA.dropFirst()) : hexRGBA
    guard hex.count == 8, let value = UInt32(hex, radix: 16) else { return nil }
    self.init(
      red: CGFloat((value >> 24) & 0xff) / 255,
      green: CGFloat((value >> 16) & 0xff) / 255,
      blue: CGFloat((value >> 8) & 0xff) / 255,
      alpha: CGFloat(value & 0xff) / 255)
  }
}

extension UIImage {
  /// An image from a base64 PNG drawn at 3x.
  convenience init?(base64PNG: String) {
    guard let data = Data(base64Encoded: base64PNG) else { return nil }
    self.init(data: data, scale: 3)
  }
}
