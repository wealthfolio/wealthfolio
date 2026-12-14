import SwiftUI
import WealthfolioKit

/// An icon, and its name where the sidebar is wide. The icon keeps its place
/// as the sidebar widens.
private struct SidebarLabel: View {
    let title: String
    let image: String
    let isExpanded: Bool

    var body: some View {
        HStack(spacing: 16) {
            PhIcon(image, size: 20)
            if isExpanded {
                Text(verbatim: title)
                    .font(Theme.textSM.weight(.medium))
                    .lineLimit(1)
                    .transition(.sidebarLabel)
            }
        }
        .foregroundStyle(Theme.foreground)
        .padding(.leading, isExpanded ? 20 : 0)
        .frame(maxWidth: .infinity, alignment: isExpanded ? .leading : .center)
        .frame(height: 48)
    }
}

/// The sidebar's flat fill: the current page's, or a lighter one under the
/// pointer.
struct SidebarButtonStyle: ButtonStyle {
    var isSelected = false

    func makeBody(configuration: Configuration) -> some View {
        Fill(label: configuration.label, isSelected: isSelected)
    }

    private struct Fill: View {
        let label: ButtonStyleConfiguration.Label
        let isSelected: Bool
        @State private var isHovered = false

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
            label
                .background(shape.fill(isSelected ? Theme.secondary : isHovered ? Theme.accent : .clear))
                .contentShape(shape)
                .onHover { isHovered = $0 }
        }
    }
}

struct SidebarItem: View {
    let destination: DesktopDestination
    let isExpanded: Bool
    @Binding var selection: DesktopDestination
    /// Set for a pinned add-on, which can leave the sidebar again.
    var unpin: (() -> Void)?
    @State private var isHovered = false

    var body: some View {
        let selected = destination == selection
        Button {
            selection = destination
        } label: {
            SidebarLabel(title: destination.title, image: destination.image, isExpanded: isExpanded)
        }
        .buttonStyle(SidebarButtonStyle(isSelected: selected))
        .help(destination.title)
        .accessibilityLabel(Text(verbatim: destination.title))
        .accessibilityAddTraits(selected ? .isSelected : [])
        .overlay(alignment: .trailing) {
            if let unpin, isExpanded, isHovered {
                Menu {
                    Button(action: unpin) {
                        Label(L10n.t("common:layout.unpin_from_sidebar"), ph: "ph-pin-off")
                    }
                } label: {
                    PhIcon("ph-dots-three", size: 16).frame(width: 32, height: 32)
                }
                .menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonStyle(.plain)
                .padding(.trailing, 4)
                .accessibilityLabel(L10n.t("common:layout.addon_options", destination.title))
            }
        }
        .onHover { isHovered = $0 }
        .contextMenu {
            if let unpin {
                Button(action: unpin) { Label(L10n.t("common:layout.unpin_from_sidebar"), ph: "ph-pin-off") }
            }
        }
    }
}

/// The add-ons that are not pinned, in a list beside the sidebar.
struct SidebarAddonsButton: View {
    let pages: [AddonPageLink]
    let isExpanded: Bool
    @Binding var selection: DesktopDestination
    let pin: (AddonPageLink) -> Void
    @State private var isOpen = false

    var body: some View {
        Button {
            isOpen = true
        } label: {
            SidebarLabel(title: L10n.t("common:addons"), image: "ph-addons", isExpanded: isExpanded)
        }
        .buttonStyle(SidebarButtonStyle(isSelected: pages.contains { selection == .page(.addon($0)) }))
        .help(L10n.t("common:addons"))
        .accessibilityLabel(L10n.t("common:addons"))
        .popover(isPresented: $isOpen, arrowEdge: .trailing) {
            VStack(spacing: 0) {
                ForEach(pages) { page in
                    HStack(spacing: 4) {
                        Button {
                            isOpen = false
                            selection = .page(.addon(page))
                        } label: {
                            HStack(spacing: 12) {
                                PhIcon("ph-addons", size: 20)
                                Text(verbatim: page.title).font(Theme.textSM.weight(.medium))
                                Spacer(minLength: 24)
                            }
                            .padding(.horizontal, 12)
                            .frame(height: 48)
                        }
                        .buttonStyle(SidebarButtonStyle(isSelected: selection == .page(.addon(page))))
                        Button {
                            isOpen = false
                            pin(page)
                        } label: {
                            PhIcon("ph-pin", size: 16).frame(width: 32, height: 32).contentShape(Circle())
                        }
                        .buttonStyle(.plain)
                        .help(L10n.t("common:layout.pin_to_sidebar"))
                        .accessibilityLabel(L10n.t("common:layout.pin_addon_to_sidebar", page.title))
                    }
                }
            }
            .foregroundStyle(Theme.foreground)
            .padding(8)
            .frame(minWidth: 224)
            .presentationBackground(Theme.card)
        }
    }
}

/// Opens the launcher, as ⌘K does: a magnifier, or a field's outline where the
/// sidebar is wide.
struct SidebarSearchButton: View {
    let isExpanded: Bool
    let action: () -> Void
    @State private var isHovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: isExpanded ? 24 : 14, style: .continuous)
        Button(action: action) {
            HStack(spacing: 16) {
                PhIcon("ph-magnifying-glass", size: 20)
                    .foregroundStyle(Theme.foreground.opacity(0.6))
                if isExpanded {
                    Text(L10n.t("common:layout.search"))
                        .font(Theme.textSM)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .transition(.sidebarLabel)
                    Text(verbatim: "⌘K")
                        .font(Theme.text2XS.weight(.medium).monospaced())
                        .foregroundStyle(Theme.mutedForeground)
                        .padding(.horizontal, 6)
                        .frame(height: 20)
                        .background(Theme.pageTop, in: RoundedRectangle(cornerRadius: 4))
                        .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(Theme.border))
                        .fixedSize()
                        .transition(.sidebarLabel)
                }
            }
            .padding(.horizontal, isExpanded ? 16 : 0)
            .frame(maxWidth: .infinity)
            .frame(height: 48)
            .background(shape.fill(fill))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .keyboardShortcut("k")
        .onHover { isHovered = $0 }
        .help(L10n.t("common:layout.search_shortcut", "⌘K"))
        .accessibilityLabel(L10n.t("common:search"))
    }

    private var fill: Color {
        if isExpanded { return Theme.muted.opacity(isHovered ? 0.8 : 0.5) }
        return isHovered ? Theme.accent : .clear
    }
}
