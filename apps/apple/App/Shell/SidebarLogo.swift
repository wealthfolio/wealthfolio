import SwiftUI
import WealthfolioKit

/// The logo at the top of the sidebar, a way back to the dashboard
/// (`app-sidebar.tsx`). Collapsing the sidebar turns it over; a pointer over
/// it turns it a quarter clockwise.
struct SidebarLogo: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let isExpanded: Bool
    let action: () -> Void
    @State private var isHovered = false

    var body: some View {
        HStack(spacing: 8) {
            Button(action: action) {
                Image("Logo")
                    .resizable()
                    .interpolation(.high)
                    .frame(width: 40, height: 40)
                    .clipShape(Circle())
                    // Counted the other way on the back, so it looks the same.
                    .rotationEffect(.degrees(quarterTurn))
                    .rotation3DEffect(
                        .degrees(isExpanded || reduceMotion ? 0 : 180), axis: (x: 0, y: 1, z: 0), perspective: 0.1
                    )
                    .animation(reduceMotion ? nil : .easeInOut(duration: 1), value: isExpanded)
                    .animation(reduceMotion ? nil : .easeInOut(duration: 1), value: isHovered)
                    .background {
                        Circle().fill(Theme.card).shadow(color: .black.opacity(0.1), radius: 7, y: 8).padding(2)
                    }
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .onHover { isHovered = $0 }
            .accessibilityLabel(L10n.t("common:app_name"))

            if isExpanded {
                Text(L10n.t("common:app_name"))
                    .font(Theme.wordmark)
                    .foregroundStyle(Theme.foreground.opacity(0.9))
                    .fixedSize()
                    .transition(.sidebarLabel)
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity)
    }

    private var quarterTurn: Double {
        guard isHovered, !reduceMotion else { return 0 }
        return isExpanded ? 90 : -90
    }
}

extension AnyTransition {
    /// A label fades in once the sidebar has started to widen.
    static var sidebarLabel: AnyTransition {
        .asymmetric(insertion: .opacity.animation(.easeInOut(duration: 0.3).delay(0.1)), removal: .identity)
    }
}
