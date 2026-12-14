import SwiftUI
import WealthfolioKit

/// Pages side by side that a swipe or a header pill switches, as the web
/// phone app's dashboard and insights tabs do.
struct PagedView<Selection: Hashable, Content: View>: View {
    @Binding var selection: Selection
    /// The selected page shows its figures, so its neighbours can be drawn:
    /// drawing them all at once holds up the first one.
    var drawsNeighbours = true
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
                            Group {
                                if drawsNeighbours || tag == selection { page } else { Color.clear }
                            }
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
        // The page beside this one would show through an iPad's sidebar.
        .clipShape(SideClip())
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

#if os(iOS)
/// Cuts at the sides and lets the top and foot run on under the bars.
private struct SideClip: Shape {
    func path(in rect: CGRect) -> Path {
        Path(rect.insetBy(dx: 0, dy: -400))
    }
}
#endif

/// The web phone app's page pill: the current page shows its icon and name,
/// the others their icon only, on a grey track. `labelled` gives every page
/// its name, as the desktop app's toggle does. Every page keeps its name for
/// VoiceOver.
struct PageSwitcher<Value: Hashable>: View {
    let options: [(value: Value, label: String, icon: String)]
    @Binding var selection: Value
    var labelled = false
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .footnote) private var labelSize: CGFloat = 14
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
                                .font(.system(size: labelSize, weight: .medium))
                                .lineLimit(1)
                                .fixedSize()
                                .transition(.opacity)
                        }
                    }
                    .foregroundStyle(
                        selected ? Theme.foreground : Theme.mutedForeground
                    )
                    .frame(height: labelled ? 32 : nil)
                    .padding(.vertical, labelled ? 0 : 7)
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
        .padding(labelled ? 4 : 3)
        .background(Capsule().fill(Theme.muted.opacity(0.6)))
        // What scrolls under the header blurs behind the pill.
        .background(.ultraThinMaterial, in: .capsule)
        .sensoryFeedback(.selection, trigger: selection)
    }
}

extension View {
    /// The header over a set of pages: their pill, then the page's round
    /// buttons (`swipable-page.tsx`).
    func pageHeader<Value: Hashable, Actions: View>(
        _ options: [(value: Value, label: String, icon: String)],
        selection: Binding<Value>,
        @ViewBuilder actions: () -> Actions = { EmptyView() }
    ) -> some View {
        modifier(PageHeader(options: options, selection: selection, actions: actions()))
    }
}

/// On a phone the pill is centred and the buttons keep to the trailing edge;
/// wider, the pill names every page and starts at the leading edge. A
/// navigation bar would join the buttons and push the pill off centre, so
/// the iPhone and iPad header is a bar of its own.
private struct PageHeader<Value: Hashable, Actions: View>: ViewModifier {
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif
    let options: [(value: Value, label: String, icon: String)]
    @Binding var selection: Value
    let actions: Actions

    /// The header keeps to one row however large the text.
    private func pill(labelled: Bool) -> some View {
        PageSwitcher(options: options, selection: $selection, labelled: labelled)
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
    }

    func body(content: Content) -> some View {
        #if os(macOS)
        content.toolbar {
            ToolbarItem(placement: .navigation) {
                pill(labelled: true)
            }
            .sharedBackgroundVisibility(.hidden)
            // Keeps the buttons at the trailing edge.
            ToolbarSpacer(.flexible)
            ToolbarItem(placement: .primaryAction) {
                HStack(spacing: 8) { actions }
            }
            .sharedBackgroundVisibility(.hidden)
        }
        #else
        content
            .safeAreaBar(edge: .top) {
                if sizeClass == .regular {
                    HStack(spacing: 8) {
                        pill(labelled: true)
                        Spacer()
                        actions
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .padding(.bottom, 4)
                } else {
                    CentredHeaderLayout(spacing: 8) {
                        pill(labelled: false)
                        HStack(spacing: 8) { actions }
                    }
                    .padding(.horizontal, 12)
                    .padding(.bottom, 8)
                }
            }
            .toolbarVisibility(.hidden, for: .navigationBar)
        #endif
    }
}

#if os(iOS)
/// Centres its first view and puts the second at the trailing edge; where
/// they would meet, the first gives way.
private struct CentredHeaderLayout: Layout {
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        return CGSize(
            width: proposal.width ?? sizes.reduce(0) { $0 + $1.width },
            height: sizes.map(\.height).max() ?? 0
        )
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let pill = subviews.first else { return }
        let pillSize = pill.sizeThatFits(.unspecified)
        var x = bounds.midX - pillSize.width / 2
        if let actions = subviews.dropFirst().first {
            let size = actions.sizeThatFits(.unspecified)
            if size.width > 0 { x = min(x, bounds.maxX - size.width - spacing - pillSize.width) }
            actions.place(
                at: CGPoint(x: bounds.maxX - size.width, y: bounds.midY - size.height / 2), proposal: .unspecified
            )
        }
        pill.place(
            at: CGPoint(x: max(bounds.minX, x), y: bounds.midY - pillSize.height / 2), proposal: .unspecified
        )
    }
}
#endif

extension View {
    /// A page header's round button: the icon of a button or menu on its own
    /// disc.
    func headerButtonLabel() -> some View {
        frame(width: 36, height: 36)
            .glassEffect(.regular.interactive(), in: .circle)
            .contentShape(Circle().inset(by: -4))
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

/// A link to a screen this app does not have yet: it opens a page that says
/// so and where to do it for now.
struct NotInNativeLink<Label: View>: View {
    let title: String
    let image: String
    @ViewBuilder let label: () -> Label

    var body: some View {
        NavigationLink {
            NotInNativeView(title: title, image: image).navigationTitle(title)
        } label: {
            label().contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// The quiet text of a card's link.
struct CardLinkText: View {
    let text: String
    var showsCaret = false

    init(_ text: String, showsCaret: Bool = false) {
        self.text = text
        self.showsCaret = showsCaret
    }

    var body: some View {
        HStack(spacing: 4) {
            Text(verbatim: text).lineLimit(1)
            if showsCaret { PhIcon("ph-caret-right", size: 10) }
        }
        .font(Theme.textXS)
        .foregroundStyle(Theme.mutedForeground)
        .frame(minHeight: 28)
        .contentShape(Rectangle())
    }
}
