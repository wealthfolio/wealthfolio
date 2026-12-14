import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Up to five goals with their progress (`pages/dashboard/goals.tsx`). The
/// rows do not open anything until this app has a Goals page.
struct GoalsCard: View {
    @Environment(AppModel.self) private var app
    let goals: LoadablePart<DashboardGoals>

    var body: some View {
        VStack(spacing: 10) {
            CardTitle(L10n.t("common:goals")) {
                NavigationLink {
                    MoreDestination.goals.screen
                } label: {
                    CardLinkText(L10n.t("dashboard:view_all"), showsCaret: true)
                }
                .buttonStyle(.plain)
            }
            if let goals = goals.value {
                list(goals)
            } else if let message = goals.errorMessage {
                PartError(title: L10n.t("dashboard:could_not_load_goals"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: 100)
                    .card()
            }
        }
    }

    @ViewBuilder private func list(_ goals: DashboardGoals) -> some View {
        if goals.goals.isEmpty {
            Text(L10n.t("dashboard:goals.no_goals_set"))
                .font(Theme.textSM)
                .foregroundStyle(Theme.mutedForeground)
                .frame(maxWidth: .infinity, minHeight: 60)
                .card()
        } else {
            VStack(spacing: 0) {
                ForEach(goals.goals, id: \.id) { goal in
                    row(goal)
                    if goal.id != goals.goals.last?.id { Hairline() }
                }
                if goals.hiddenCount > 0 {
                    Hairline()
                    Text(L10n.plural("dashboard:goals.more_goals", count: Int(goals.hiddenCount)))
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 12)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 4)
            .card(padding: 0)
        }
    }

    private func row(_ goal: DashboardGoal) -> some View {
        let formatter = app.formatter
        let current = goal.currentValue.map { formatter.compactAmount($0, currency: goal.currency) }
        let target = goal.target.map { formatter.compactAmount($0, currency: goal.currency) }
        return VStack(spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(verbatim: goal.title)
                            .font(Theme.textBase.weight(.semibold))
                            .foregroundStyle(Theme.foreground)
                            .lineLimit(1)
                        Circle()
                            .fill(Self.color(goal.health))
                            .frame(width: 6, height: 6)
                            .accessibilityLabel(Self.status(goal.health) ?? "")
                            .accessibilityHidden(Self.status(goal.health) == nil)
                        if goal.isReached {
                            PhIcon("ph-check-circle", size: 14)
                                .foregroundStyle(Theme.success)
                                .accessibilityLabel(L10n.t("goals:card.achieved"))
                        }
                    }
                    Text(verbatim: "\(current ?? L10n.t("performance:not_available")) / \(target ?? "–")")
                        .font(Theme.textSM)
                        .monospacedDigit()
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                VStack(alignment: .trailing, spacing: 3) {
                    Text(verbatim: goal.currentValue == nil
                        ? L10n.t("performance:not_available")
                        : formatter.percent(Decimal(goal.progress ?? 0), signed: false, digits: 0))
                        .font(Theme.textBase.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(Theme.foreground)
                    Text(Labels.timeLeft(goal.timeLeft))
                        .font(Theme.textSM)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                }
            }
            ProportionBar(share: goal.progress ?? 0, color: Theme.success)
        }
        .padding(.vertical, 14)
        .accessibilityElement(children: .combine)
    }

    private static func color(_ health: String) -> Color {
        switch health {
        case "off_track": Theme.destructive
        case "at_risk": Theme.warning
        case "on_track": Theme.success
        default: Theme.mutedForeground
        }
    }

    private static func status(_ health: String) -> String? {
        switch health {
        case "off_track": L10n.t("goals:card.off_track")
        case "at_risk": L10n.t("goals:card.at_risk")
        case "on_track": L10n.t("spending:hero.onTrack")
        default: nil
        }
    }
}

/// A rounded track filled up to `share`.
struct ProportionBar: View {
    let share: Double
    let color: Color
    var height: CGFloat = 6

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.muted)
                Capsule()
                    .fill(color)
                    .frame(width: geometry.size.width * min(max(share, 0), 1))
            }
        }
        .frame(height: height)
        .accessibilityHidden(true)
    }
}
