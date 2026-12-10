import SwiftUI
import WealthfolioKit

/// Pages side by side that a swipe or a header pill switches, as the web
/// phone app's dashboard and insights tabs do.
struct PagedView<Selection: Hashable, Content: View>: View {
    @Binding var selection: Selection
    @ViewBuilder let content: () -> Content

    var body: some View {
        TabView(selection: $selection) { content() }
            #if os(iOS)
            .tabViewStyle(.page(indexDisplayMode: .never))
            #endif
            .background(PageBackground())
    }
}

/// The web phone app's page pill: the current page shows its icon and name,
/// the others their icon only, on a grey track. Every page keeps its name for
/// VoiceOver.
struct PageSwitcher<Value: Hashable>: View {
    let options: [(value: Value, label: String, icon: String)]
    @Binding var selection: Value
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
                        if selected {
                            Text(verbatim: option.label)
                                .font(.footnote.weight(.semibold))
                                .lineLimit(1)
                                .fixedSize()
                                .transition(.opacity)
                        }
                    }
                    .foregroundStyle(selected ? Theme.foreground : Theme.mutedForeground)
                    .padding(.vertical, 7)
                    .padding(.horizontal, selected ? 12 : 9)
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
                                .shadow(color: .black.opacity(colorScheme == .dark ? 0.5 : 0.1), radius: 3, y: 2)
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
        .padding(3)
        .background(Capsule().fill(Theme.secondary))
        .sensoryFeedback(.selection, trigger: selection)
    }
}

/// The wash behind a dashboard chart: the gain colour, or the loss colour
/// when the figure is negative, fading out at both ends.
struct ChartWash: View {
    let negative: Bool

    var body: some View {
        let color = negative ? Theme.loss : Theme.gain
        LinearGradient(
            stops: [
                .init(color: color.opacity(0), location: 0),
                .init(color: color.opacity(0.1), location: 0.45),
                .init(color: color.opacity(0.12), location: 0.75),
                .init(color: color.opacity(0), location: 1),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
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
