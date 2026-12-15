import SwiftUI

/// A Phosphor icon from the asset catalog (scripts/generate-icons.py), tinted
/// by the foreground style. Unlike SF Symbols, asset images do not follow the
/// font, so each use gives its size.
struct PhIcon: View {
    let name: String
    var size: CGFloat

    init(_ name: String, size: CGFloat = 20) {
        self.name = name
        self.size = size
    }

    var body: some View {
        Image(name)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
    }
}

extension Label where Title == Text, Icon == PhIcon {
    /// A label with a Phosphor icon sized to sit beside its text.
    init(_ title: String, ph name: String, size: CGFloat = 16) {
        self.init {
            Text(verbatim: title)
        } icon: {
            PhIcon(name, size: size)
        }
    }
}

/// An icon on a soft rounded tile, at the leading edge of a card's row.
struct IconTile: View {
    let icon: String

    init(_ icon: String) {
        self.icon = icon
    }

    var body: some View {
        PhIcon(icon, size: 18)
            .foregroundStyle(Theme.mutedForeground)
            .frame(width: 36, height: 36)
            .background(Theme.foreground.opacity(0.06), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .accessibilityHidden(true)
    }
}

/// The icon for each account type (`account-type-icons.ts`); anything else
/// gets the wallet.
enum AccountTypeIcon {
    static func name(_ type: String) -> String {
        switch type {
        case "SECURITIES": "category-Briefcase"
        case "CASH": "category-DollarSign"
        case "CREDIT_CARD": "category-CreditCard"
        case "CRYPTOCURRENCY": "ph-bitcoin"
        default: "ph-wallet"
        }
    }
}

/// An empty or error state's headline with its Phosphor icon.
struct EmptyStateLabel: View {
    let title: String
    let icon: String

    init(_ title: String, icon: String) {
        self.title = title
        self.icon = icon
    }

    var body: some View {
        Label {
            Text(verbatim: title)
        } icon: {
            PhIcon(icon, size: 44)
        }
    }
}
