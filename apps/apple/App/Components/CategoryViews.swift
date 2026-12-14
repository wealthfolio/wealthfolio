import SwiftUI
import WealthfolioKit

/// The icon a spending category is saved with ("Utensils"), or a tag.
struct CategoryIcon: View {
    let name: String?
    var size: CGFloat = 16

    var body: some View {
        PhIcon(Self.asset(name), size: size)
            .accessibilityHidden(true)
    }

    private static func asset(_ name: String?) -> String {
        guard let name else { return "category-Tag" }
        let asset = "category-\(name)"
        #if canImport(UIKit)
        return UIImage(named: asset) == nil ? "category-Tag" : asset
        #else
        return NSImage(named: asset) == nil ? "category-Tag" : asset
        #endif
    }
}

/// A category as a pill tinted with its colour.
struct CategoryBadge: View {
    let name: String
    let color: Color?
    let icon: String?

    var body: some View {
        HStack(spacing: 4) {
            CategoryIcon(name: icon, size: 12)
            Text(verbatim: name)
                .textCase(.uppercase)
                .font(Theme.text2XS.weight(.semibold))
                .tracking(0.4)
                .lineLimit(1)
        }
        .foregroundStyle(color ?? Theme.mutedForeground)
        .padding(.horizontal, 8)
        .padding(.vertical, 2)
        .background(Capsule().fill(color?.opacity(0.12) ?? Theme.muted))
    }
}
