import SwiftUI
import WealthfolioKit

/// Pages side by side that a swipe or a header pill switches, as the web
/// phone app's dashboard and insights tabs do.
struct PagedView<Selection: Hashable, Content: View>: View {
    @Binding var selection: Selection
    @ViewBuilder let content: () -> Content
    #if os(iOS)
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var visible: Selection?
    #endif

    var body: some View {
        #if os(iOS)
        // Not a paged TabView: that keeps its pages between the bars, and
        // these scroll under their glass.
        ScrollView(.horizontal) {
            HStack(spacing: 0) {
                Group(subviews: content()) { pages in
                    ForEach(pages) { page in
                        if let tag = page.containerValues.tag(for: Selection.self) {
                            page
                                .containerRelativeFrame(.horizontal)
                                .accessibilityHidden(tag != selection)
                                .id(tag)
                        }
                    }
                }
            }
            .scrollTargetLayout()
        }
        .scrollTargetBehavior(.paging)
        .scrollPosition(id: $visible)
        // Opens on the selected page: a position set before the pages have
        // a size is dropped.
        .onGeometryChange(for: Bool.self) { $0.size.width > 0 } action: { if $0 { visible = selection } }
        .onChange(of: selection) { _, page in
            guard visible != page else { return }
            withAnimation(reduceMotion ? nil : .snappy) { visible = page }
        }
        .onChange(of: visible) { _, page in
            if let page { selection = page }
        }
        .scrollIndicators(.hidden)
        .scrollEdgeEffectStyle(.soft, for: .vertical)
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

/// The page pill in the toolbar, at the leading edge and without the toolbar's
/// glass. The web centres it on a phone; here a page with two buttons leaves
/// no room for that, and the pill would move from page to page.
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
        ToolbarItem(placement: .topBarLeading) {
            PageSwitcher(options: options, selection: $selection)
        }
        .sharedBackgroundVisibility(.hidden)
        // The pill names the page.
        ToolbarItem(placement: .principal) { Color.clear.frame(width: 1, height: 1).accessibilityHidden(true) }
        #endif
    }
}

/// The dashboards' wash, as on the web (`dashboard-content.tsx`,
/// `net-worth-content.tsx`): the chart and everything under it share one
/// gradient of the page's colour, clear at the chart's top, 15% halfway
/// down and 30% at the foot.
struct DashboardWash: View {
    let color: Color

    var body: some View {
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
    func dashboardWash(_ color: Color, minHeight: CGFloat) -> some View {
        frame(maxWidth: .infinity, minHeight: max(0, minHeight), alignment: .top)
            .background {
                // Its foot carries on under the tab bar and past the end of
                // the scroll.
                DashboardWash(color: color)
                    .overlay(alignment: .bottom) {
                        Rectangle().fill(color.opacity(0.3)).frame(height: 600).offset(y: 600)
                    }
            }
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
