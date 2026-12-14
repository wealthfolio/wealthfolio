import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The period's latest transactions by day (`recent-activity-card.tsx`). The
/// full list they come from has no screen in this app yet.
struct RecentSpendingCard: View {
    @Environment(AppModel.self) private var app
    let part: LoadablePart<RecentSpending>
    let today: CalendarDay

    var body: some View {
        VStack(spacing: 10) {
            CardTitle(L10n.t("spending:dashboard.recentActivity")) {
                if let count = part.value?.uncategorizedCount, count > 0 {
                    CardNote("\(L10n.t("spending:dashboard.uncategorized")) · \(count)")
                }
            }
            if let recent = part.value {
                let days = recent.days
                VStack(spacing: 0) {
                    if days.isEmpty {
                        Text(L10n.t("spending:dashboard.noRecentActivity"))
                            .font(.caption)
                            .foregroundStyle(Theme.mutedForeground)
                            .frame(maxWidth: .infinity, minHeight: 60)
                    }
                    ForEach(Array(days.enumerated()), id: \.element.day) { index, group in
                        if index > 0 { Hairline() }
                        VStack(alignment: .leading, spacing: 2) {
                            CardNote(name(group.day)).accessibilityAddTraits(.isHeader)
                            ForEach(group.activities, id: \.activityId) { row($0) }
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 12)
                    }
                }
                .card(padding: 0)
                .opacity(part.isStale ? 0.5 : 1)
            } else if let message = part.errorMessage {
                PartError(title: L10n.t("spending:tabContent.loadError"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView().frame(maxWidth: .infinity, minHeight: 120).card()
            }
        }
    }

    private func name(_ day: String) -> String {
        guard let date = CalendarDay(day) else { return day }
        if date == today { return L10n.t("spending:dashboard.today") }
        if date == today.previous { return L10n.t("spending:dashboard.yesterday") }
        return app.formatter.date(date, parts: .dateTime.weekday(.abbreviated).month(.abbreviated).day())
    }

    private func row(_ activity: SpendingActivity) -> some View {
        HStack(spacing: 10) {
            Text(verbatim: activity.payee ?? L10n.t("spending:dashboard.noPayee"))
                .italic(activity.payee == nil)
                .fontWeight(.medium)
                .foregroundStyle(activity.payee == nil ? Theme.mutedForeground : Theme.foreground)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let category = activity.category {
                CategoryBadge(
                    name: Labels.spendingCategory(category.id, name: category.name),
                    color: Color(stored: category.color),
                    icon: category.icon
                )
                .layoutPriority(1)
            } else if activity.needsReview {
                ReviewBadge().layoutPriority(1)
            }
            Text(verbatim: app.formatter.signedAmount(
                activity.isOutflow ? -activity.amount : activity.amount, currency: activity.currency
            ))
            .fontWeight(.semibold)
            .monospacedDigit()
            .foregroundStyle(activity.isOutflow ? Theme.foreground : Theme.success)
            .layoutPriority(2)
        }
        .font(.footnote)
        .lineLimit(1)
        .frame(minHeight: 32)
        .accessibilityElement(children: .combine)
    }
}

/// Marks a transaction that still needs a category.
private struct ReviewBadge: View {
    var body: some View {
        HStack(spacing: 4) {
            PhIcon("ph-warning-circle", size: 10).accessibilityHidden(true)
            Text(L10n.t("spending:dashboard.uncategorized"))
                .textCase(.uppercase)
                .font(.caption2.weight(.semibold))
                .tracking(0.4)
                .lineLimit(1)
        }
        .foregroundStyle(Theme.warning)
        .padding(.horizontal, 8)
        .padding(.vertical, 2)
        .background(Capsule().fill(Theme.warning.opacity(0.1)).strokeBorder(Theme.warning.opacity(0.35), lineWidth: 1))
    }
}

/// What stands out in the period: spending well above the one before,
/// transactions without a category, and no rules to give them one. Acting on
/// them needs the Transactions and rules screens.
struct SpendingSignals: View {
    @Environment(AppModel.self) private var app
    let overview: SpendingOverview?

    private struct Signal: Identifiable {
        let id: Int
        let mark: String
        let color: Color
        let title: Text
        let detail: String
    }

    var body: some View {
        let signals = overview.map(signals) ?? []
        if !signals.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    PhIcon("ph-warning-circle", size: 16)
                        .foregroundStyle(Theme.spending)
                        .accessibilityHidden(true)
                    Text(L10n.t("spending:tabContent.worthALook"))
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Theme.foreground)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 8)
                    Text(L10n.plural("spending:tabContent.signalCount", count: signals.count))
                        .font(.caption)
                        .foregroundStyle(Theme.mutedForeground)
                }
                ForEach(signals) { signal in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(verbatim: signal.mark)
                            .font(.callout.weight(.bold))
                            .foregroundStyle(signal.color)
                            .frame(width: 16)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            signal.title.foregroundStyle(Theme.foreground)
                            Text(verbatim: signal.detail).foregroundStyle(Theme.mutedForeground)
                        }
                    }
                    .font(.caption)
                    .accessibilityElement(children: .combine)
                }
            }
            .quietCard()
        }
    }

    private func signals(_ overview: SpendingOverview) -> [Signal] {
        let formatter = app.formatter
        func text(_ key: String) -> String { L10n.t("spending:tabContent.\(key)") }
        var signals: [Signal] = []
        if let ratio = overview.abovePrior, let change = overview.change {
            let above = Text(verbatim: L10n.t(
                "spending:tabContent.pctAbove", formatter.percent(ratio, signed: false, digits: 0)
            )).bold()
            signals.append(Signal(
                id: 0, mark: "!", color: Theme.warning,
                title: Text("\(Text(verbatim: text("spendingAbovePrefix"))) \(above) \(Text(verbatim: text("thePriorPeriod")))"),
                detail: L10n.t(
                    "spending:tabContent.moreThan",
                    formatter.amount(change.amount, currency: overview.currency),
                    formatter.amount(change.prior, currency: overview.currency)
                )
            ))
        }
        if overview.uncategorizedCount > 0 {
            let count = Text(verbatim: L10n.plural(
                "spending:tabContent.uncategorizedCount", count: Int(overview.uncategorizedCount)
            )).bold()
            let total = formatter.amount(overview.uncategorizedAmount, currency: overview.currency)
            signals.append(Signal(
                id: 1, mark: "+", color: Theme.spending,
                title: Text("\(count) \(Text(verbatim: "\(text("totaling")) \(total)."))"),
                detail: text("categorizeToImprove")
            ))
        }
        if overview.hasNoRules {
            signals.append(Signal(
                id: 2, mark: "!", color: Theme.warning,
                title: Text(verbatim: text("noRulesSet")), detail: text("automateMatching")
            ))
        }
        return signals
    }
}

/// The event that matters most in the period and what it cost
/// (`events-card.tsx`). Events are made and opened in screens this app does
/// not have yet.
struct SpendingEventCard: View {
    @Environment(AppModel.self) private var app
    let part: LoadablePart<SpendingEvent?>

    var body: some View {
        if let value = part.value {
            Group {
                if let event = value {
                    card(event)
                } else {
                    VStack(alignment: .leading, spacing: 12) {
                        heading(L10n.t("spending:eventsCard.title"), L10n.t("spending:eventsCard.noEventsInPeriod"))
                        Text(L10n.t("spending:eventsCard.createPrompt"))
                            .font(.caption)
                            .foregroundStyle(Theme.mutedForeground)
                    }
                }
            }
            .quietCard()
            .opacity(part.isStale ? 0.5 : 1)
        } else if let message = part.errorMessage {
            PartError(title: L10n.t("spending:events.loadError"), message: message) { app.noteLocalChange() }
        } else {
            ProgressView().frame(maxWidth: .infinity, minHeight: 80).quietCard()
        }
    }

    private func text(_ key: String) -> String { L10n.t("spending:eventsCard.\(key)") }
    private func days(_ key: String, _ count: Int64) -> String {
        L10n.plural("spending:eventsCard.\(key)", count: Int(count))
    }

    private func heading(_ title: String, _ detail: String, icon: String = "ph-calendar") -> some View {
        HStack(spacing: 8) {
            PhIcon(icon, size: 16)
                .foregroundStyle(Theme.spending)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                    .accessibilityAddTraits(.isHeader)
                Text(verbatim: detail)
                    .font(.caption2)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
        .lineLimit(1)
    }

    @ViewBuilder private func card(_ event: SpendingEvent) -> some View {
        let formatter = app.formatter
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                heading(event.name, dates(event), icon: isRecent(event) ? "ph-clock-counter-clockwise" : "ph-calendar")
                Spacer(minLength: 8)
                Text(verbatim: tag(event.phase))
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(Theme.spending)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Capsule().fill(Theme.spending.opacity(0.2)))
            }
            if event.spent > 0 {
                VStack(alignment: .leading, spacing: 2) {
                    headline(formatter.amount(event.spent, currency: event.currency))
                    quiet([
                        text(isRecent(event) ? "total" : "spentSoFar"),
                        L10n.plural("spending:eventsCard.transactionCount", count: Int(event.transactionCount)),
                        progress(event),
                    ].joined(separator: " · "))
                }
                Hairline()
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) { comparison(event) }
                    VStack(alignment: .leading, spacing: 4) { comparison(event) }
                }
                .font(.caption2)
                if !event.topCategories.isEmpty {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { categories(event) }
                        VStack(alignment: .leading, spacing: 6) { categories(event) }
                    }
                }
            } else if case .upcoming(let daysUntil) = event.phase {
                VStack(alignment: .leading, spacing: 2) {
                    headline(days("daysValue", daysUntil))
                    quiet(L10n.t(
                        "spending:eventsCard.untilPlanned", event.name, days("daysPlanned", event.totalDays)
                    ))
                }
            } else {
                quiet(progress(event))
            }
        }
        .monospacedDigit()
    }

    private func headline(_ text: String) -> some View {
        Text(verbatim: text)
            .font(.title2.weight(.bold))
            .tracking(-0.4)
            .foregroundStyle(Theme.foreground)
    }

    private func quiet(_ text: String) -> some View {
        Text(verbatim: text).font(.caption).foregroundStyle(Theme.mutedForeground)
    }

    private func isRecent(_ event: SpendingEvent) -> Bool {
        if case .recent = event.phase { true } else { false }
    }

    private func tag(_ phase: EventPhase) -> String {
        switch phase {
        case .active: text("tagActive")
        case .upcoming: text("tagSoon")
        case .recent: text("tagRecent")
        case .past: text("tagPeriod")
        }
    }

    private func dates(_ event: SpendingEvent) -> String {
        guard let start = CalendarDay(event.start), let end = CalendarDay(event.end) else { return "" }
        return app.formatter.dates(from: start, to: end)
    }

    private func progress(_ event: SpendingEvent) -> String {
        switch event.phase {
        case .active(let day, let daysLeft):
            L10n.t("spending:eventsCard.dayProgress", "\(day)", "\(event.totalDays)", days("daysLeft", daysLeft))
        case .upcoming(let daysUntil): days("untilStart", daysUntil)
        case .recent(let daysSince): days("wrappedAgo", daysSince)
        case .past: days("inSelectedPeriod", event.totalDays)
        }
    }

    @ViewBuilder private func comparison(_ event: SpendingEvent) -> some View {
        let perDay = Text(verbatim: app.formatter.amount(event.perDay, currency: event.currency))
            .fontWeight(.semibold)
            .foregroundStyle(Theme.foreground)
        Text("\(perDay) \(Text(verbatim: text("perDay")))").foregroundStyle(Theme.mutedForeground)
        if let multiple = event.typicalMultiple {
            Text(verbatim: "\(multiple >= 1 ? "↑" : "↓") " + L10n.t(
                "spending:eventsCard.vsTypical",
                multiple.formatted(.number.precision(.fractionLength(1)).locale(app.formatter.locale)),
                "\(event.totalDays)"
            ))
            .foregroundStyle(multiple >= 1.25 ? Theme.destructive : multiple >= 0.85 ? Theme.mutedForeground : Theme.success)
        }
    }

    @ViewBuilder private func categories(_ event: SpendingEvent) -> some View {
        CardNote(text("top"))
        ForEach(Array(event.topCategories.enumerated()), id: \.offset) { _, category in
            let color = Color(stored: category.color) ?? Theme.spending
            HStack(spacing: 6) {
                CategoryIcon(name: category.icon, size: 14)
                Text(verbatim: category.categoryId.map { Labels.spendingCategory($0, name: category.name) } ?? text("uncategorized"))
                    .foregroundStyle(Theme.foreground.opacity(0.85))
                Text(verbatim: app.formatter.amount(category.amount, currency: event.currency)).opacity(0.8)
            }
            .font(.caption2.weight(.medium))
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(Capsule().fill(color.opacity(0.12)))
            .accessibilityElement(children: .combine)
        }
    }
}

private extension View {
    /// The see-through surface of the page's side notes.
    func quietCard() -> some View {
        padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                RoundedRectangle(cornerRadius: Theme.cardRadius, style: .continuous)
                    .fill(Theme.card.opacity(0.7))
                    .strokeBorder(Theme.border.opacity(0.6), lineWidth: 0.5)
            }
    }
}
