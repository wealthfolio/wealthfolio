import SwiftUI
import WealthfolioKit

/// Pages side by side that a swipe or a header pill switches, as the web
/// phone app's dashboard and insights tabs do.
struct PagedView<Selection: Hashable, Content: View>: View {
    @Binding var selection: Selection
    @ViewBuilder let content: () -> Content

    var body: some View {
        #if os(iOS)
        TabView(selection: $selection) { content() }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .background(PageBackground())
        #else
        // A Mac has no page style, and a TabView puts its own bar in the
        // toolbar: show the selected page, which the pill switches.
        Group(subviews: content()) { pages in
            ForEach(pages) { page in
                if page.containerValues.tag(for: Selection.self) == selection {
                    page
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(PageBackground())
        #endif
    }
}

/// The web phone app's page pill: the current page shows its icon and name,
/// the others their icon only, on a grey track. `labelled` gives every page
/// its name, as the desktop app's toggle does. Every page keeps its name for
/// VoiceOver.
struct PageSwitcher<Value: Hashable>: View {
    let options: [(value: Value, label: String, icon: String)]
    @Binding var selection: Value
    var labelled = false
    @Environment(\.colorScheme) private var colorScheme
    @Namespace private var thumb

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.value) { option in
                let selected = option.value == selection
                Button {
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { selection = option.value }
                } label: {
                    HStack(spacing: 6) {
                        Image(option.icon)
                            .resizable()
                            .frame(width: 16, height: 16)
                        if selected || labelled {
                            Text(verbatim: option.label)
                                .font(labelled ? .system(size: 13, weight: .medium) : .footnote.weight(.semibold))
                                .lineLimit(1)
                                .fixedSize()
                                .transition(.opacity)
                        }
                    }
                    .foregroundStyle(
                        selected ? Theme.foreground : labelled ? Theme.foreground.opacity(0.75) : Theme.mutedForeground
                    )
                    .padding(.vertical, 7)
                    .padding(.horizontal, labelled ? 14 : selected ? 12 : 9)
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
                                .shadow(
                                    color: .black.opacity(colorScheme == .dark ? 0.5 : labelled ? 0.06 : 0.1),
                                    radius: labelled ? 1.5 : 3,
                                    y: labelled ? 1 : 2
                                )
                                .matchedGeometryEffect(id: "thumb", in: thumb)
                        }
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Text(verbatim: option.label))
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(labelled ? 2 : 3)
        .background(Capsule().fill(Theme.secondary))
        .sensoryFeedback(.selection, trigger: selection)
    }
}

/// The page pill in the toolbar: centred on a phone, leading on a Mac as the
/// desktop app's header places it, without the toolbar's glass.
struct PageSwitcherItem<Value: Hashable>: ToolbarContent {
    let options: [(value: Value, label: String, icon: String)]
    @Binding var selection: Value

    var body: some ToolbarContent {
        #if os(macOS)
        ToolbarItem(placement: .navigation) {
            PageSwitcher(options: options, selection: $selection, labelled: true)
        }
        .sharedBackgroundVisibility(.hidden)
        #else
        ToolbarItem(placement: .principal) {
            PageSwitcher(options: options, selection: $selection)
        }
        #endif
    }
}

/// The dashboards' wash, as on the web (`dashboard-content.tsx`,
/// `net-worth-content.tsx`): the chart and everything under it share one
/// gradient of the gain colour (the loss colour when the figure is negative),
/// clear at the chart's top, 15% halfway down and 30% at the foot.
struct DashboardWash: View {
    let negative: Bool

    var body: some View {
        let color = negative ? Theme.loss : Theme.gain
        LinearGradient(
            stops: [
                .init(color: color.opacity(0), location: 0),
                .init(color: color.opacity(0.15), location: 0.5),
                .init(color: color.opacity(0.3), location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
    }
}

extension View {
    /// Puts the chart and what follows it on the dashboard wash, at least
    /// `minHeight` tall so the wash reaches the foot of a short page.
    func dashboardWash(negative: Bool, minHeight: CGFloat) -> some View {
        frame(maxWidth: .infinity, minHeight: max(0, minHeight), alignment: .top)
            .background(DashboardWash(negative: negative))
    }
}

/// A destination the desktop and web apps have that this app does not yet.
struct NotInNativeView: View {
    let title: String
    let image: String

    var body: some View {
        ContentUnavailableView {
            EmptyStateLabel(title, icon: image)
        } description: {
            Text(L10n.t("native:not_in_native_message"))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(PageBackground())
    }
}
