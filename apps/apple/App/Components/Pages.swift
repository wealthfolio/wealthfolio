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
    let systemImage: String

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: systemImage)
        } description: {
            Text(L10n.t("native:not_in_native_message"))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(PageBackground())
    }
}
