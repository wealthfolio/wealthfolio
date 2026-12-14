import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// A month's spending against its budget: the state in words, the spending so
/// far over the usual pace, where it is heading, and a ring per category
/// (`budget-line-chart-card.tsx`).
struct SpendingBudgetCard: View {
    @Environment(AppModel.self) private var app
    let model: SpendingModel
    let period: SpendingPeriod

    var body: some View {
        let month = model.budgetMonth(for: period)
        VStack(spacing: 10) {
            CardTitle(L10n.t("spending:budgetChart.monthlyBudget")) {
                HStack(spacing: 0) {
                    let card = model.budget.value
                    arrow("ph-caret-left", "previousBudgetMonth", card?.previousMonth)
                    Text(verbatim: app.formatter.monthName(month, short: true))
                        .textCase(.uppercase)
                        .font(Theme.text2XS.weight(.medium))
                        .monospacedDigit()
                        .foregroundStyle(Theme.foreground)
                        .frame(minWidth: 66)
                    arrow("ph-caret-right", "nextBudgetMonth", card?.nextMonth)
                }
                .background(Capsule().fill(Theme.muted.opacity(0.6)))
                BudgetLink("budgetChart.manage")
            }
            if let card = model.budget.value {
                Group {
                    if card.target > 0 {
                        BudgetFigures(card: card)
                    } else {
                        VStack(spacing: 8) {
                            Text(L10n.t("spending:budgetChart.noTarget"))
                                .font(Theme.textSM)
                                .foregroundStyle(Theme.mutedForeground)
                                .multilineTextAlignment(.center)
                            BudgetLink("budgetChart.setBudget")
                        }
                        .frame(maxWidth: .infinity, minHeight: 60)
                    }
                }
                .dashboardCard()
                .opacity(model.budget.isStale ? 0.5 : 1)
            } else if let message = model.budget.errorMessage {
                PartError(title: L10n.t("spending:tabContent.loadError"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView().frame(maxWidth: .infinity, minHeight: 200).dashboardCard()
            }
        }
    }

    private func arrow(_ icon: String, _ key: String, _ month: String?) -> some View {
        Button {
            if let month { model.pick(month: month) }
        } label: {
            PhIcon(icon, size: 11)
                .frame(width: 32, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(month == nil ? Theme.mutedForeground.opacity(0.5) : Theme.foreground)
        .disabled(month == nil)
        .accessibilityLabel(L10n.t("spending:budgetChart.\(key)"))
        .help(L10n.t("spending:budgetChart.\(key)"))
    }
}

/// Opens the budget, where it is set and changed.
private struct BudgetLink: View {
    let key: String

    init(_ key: String) { self.key = key }

    var body: some View {
        NotInNativeLink(title: L10n.t("spending:budgetChart.monthlyBudget"), image: "ph-wallet") {
            CardLinkText(L10n.t("spending:\(key)"))
        }
    }
}

private struct BudgetFigures: View {
    @Environment(AppModel.self) private var app
    let card: BudgetCard

    private var isOver: Bool { card.status == .over }

    private var color: Color {
        switch card.status {
        case .over: Theme.destructive
        case .trendingHigh: Theme.warning
        case .onTrack: Theme.success
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                PhIcon(card.status == .onTrack ? "ph-check-circle" : "ph-warning-circle", size: 16)
                    .foregroundStyle(color)
                    .accessibilityHidden(true)
                Text(verbatim: status)
                    .font(Theme.textSM.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                Spacer(minLength: 8)
                Text(card.isCurrentMonth
                    ? L10n.t("spending:budgetChart.dayOf", "\(card.day)", "\(card.daysInMonth)")
                    : text("closed"))
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground.opacity(0.7))
            }
            headline.padding(.top, 12)
            BudgetPaceChart(card: card, color: color, label: gap)
                .frame(height: 110)
                .padding(.top, 14)
            HStack {
                Text(L10n.t("spending:budgetChart.dayN", "1"))
                Spacer()
                Text(L10n.t("spending:budgetChart.dayN", "\(card.daysInMonth)"))
            }
            .font(Theme.text2XS)
            .foregroundStyle(Theme.mutedForeground.opacity(0.7))
            .accessibilityHidden(true)
            Hairline().padding(.vertical, 12)
            HStack(alignment: .top) {
                figure(text(card.isCurrentMonth ? "spentSoFar" : "spentUpper"), amount(card.spent), Theme.foreground)
                Spacer(minLength: 12)
                outlook
            }
            Hairline().padding(.vertical, 14)
            HStack {
                CardNote(text("byCategory"))
                Spacer(minLength: 8)
                BudgetLink("budgetChart.manage")
            }
            .padding(.bottom, 6)
            if card.categories.isEmpty {
                HStack(spacing: 4) {
                    Text(L10n.t("spending:budgetBars.noBudgets"))
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                    BudgetLink("budgetBars.setOne")
                }
            } else {
                rings
            }
        }
        .monospacedDigit()
    }

    private func text(_ key: String) -> String { L10n.t("spending:budgetChart.\(key)") }
    private func amount(_ value: Decimal) -> String { app.formatter.amount(value, currency: card.currency) }
    private func compact(_ value: Decimal) -> String { app.formatter.compactAmount(value, currency: card.currency) }

    private var status: String {
        switch card.status {
        case .over: text("overBudget")
        case .trendingHigh: text("trendingHigh")
        case .onTrack: text(card.isCurrentMonth ? "onTrack" : "underBudget")
        }
    }

    /// The badge at the end of the line.
    private var gap: String {
        if isOver { return L10n.t("spending:budgetChart.overBudgetAmount", compact(card.overBy)) }
        if !card.isCurrentMonth { return L10n.t("spending:budgetChart.leftAmount", compact(card.remaining)) }
        return L10n.t(
            "spending:budgetChart.\(card.paceGap < 0 ? "underBudgetAmount" : "overPaceAmount")",
            compact(abs(card.paceGap))
        )
    }

    @ViewBuilder private var headline: some View {
        VStack(alignment: .leading, spacing: 2) {
            if card.isCurrentMonth, let forecast = card.forecast, forecast.isHeadline {
                main(forecast.amount, text("forecastLower"))
                detail("↑ \(amount(forecast.overBy)) \(text("overBudgetLower"))", Theme.destructive)
                budgeted("\(amount(card.remaining)) \(text("leftTodayOf")) \(amount(card.target)) \(text("budgetedThisMonth"))")
            } else if card.isCurrentMonth {
                main(isOver ? card.overBy : card.remaining, text(isOver ? "overLower" : "leftLower"))
                budgeted("\(text("ofLower")) \(amount(card.target)) \(text("budgetedThisMonth"))")
            } else {
                main(card.spent, text("spentLower"))
                detail(
                    "\(amount(isOver ? card.overBy : card.remaining)) \(text(isOver ? "overBudgetLower" : "leftLower"))",
                    isOver ? Theme.destructive : Theme.success
                )
                budgeted("\(text("ofLower")) \(amount(card.target)) \(text("budgetedLower"))")
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func main(_ value: Decimal, _ word: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(verbatim: amount(value))
                .font(Theme.text2XL.weight(.bold))
                .tracking(-0.4)
                .foregroundStyle(Theme.foreground)
            Text(verbatim: word)
                .font(Theme.textBase.weight(.medium))
                .foregroundStyle(Theme.mutedForeground.opacity(0.7))
        }
        .lineLimit(1)
        .minimumScaleFactor(0.7)
    }

    private func detail(_ text: String, _ color: Color) -> some View {
        Text(verbatim: text).font(Theme.textXS.weight(.semibold)).foregroundStyle(color)
    }

    private func budgeted(_ text: String) -> some View {
        Text(verbatim: text).font(Theme.textXS).foregroundStyle(Theme.mutedForeground.opacity(0.8))
    }

    private func figure(
        _ label: String, _ value: String, _ color: Color, note: String? = nil, alignment: HorizontalAlignment = .leading
    ) -> some View {
        VStack(alignment: alignment, spacing: 2) {
            Text(verbatim: label)
                .textCase(.uppercase)
                .font(Theme.text2XS)
                .tracking(0.3)
                .foregroundStyle(Theme.mutedForeground.opacity(0.7))
            Text(verbatim: value).font(Theme.textSM.weight(.semibold)).foregroundStyle(color)
            if let note {
                Text(verbatim: note).font(Theme.text2XS).foregroundStyle(Theme.mutedForeground.opacity(0.7))
            }
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var outlook: some View {
        if !card.isCurrentMonth {
            figure(
                text("result"), amount(isOver ? card.overBy : card.remaining),
                isOver ? Theme.destructive : Theme.foreground,
                note: text(isOver ? "overBudgetLower" : "leftLower"), alignment: .trailing
            )
        } else if let forecast = card.forecast {
            figure(
                text("forecastUpper"), amount(forecast.amount),
                forecast.overBy > 0 ? Theme.destructive : Theme.foreground,
                note: text(forecast.usesHistory ? "vsLast3Months" : "atCurrentPace"), alignment: .trailing
            )
        } else {
            figure(
                text("forecastUpper"), "—", Theme.mutedForeground,
                note: text("moreDataNeeded"), alignment: .trailing
            )
        }
    }

    private var rings: some View {
        ScrollView(.horizontal) {
            HStack(alignment: .top, spacing: 12) {
                ForEach(card.categories, id: \.categoryId) { BudgetRing(category: $0, currency: card.currency) }
            }
            .padding(.trailing, 24)
        }
        .scrollIndicators(.hidden)
        .mask {
            HStack(spacing: 0) {
                Rectangle()
                LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing).frame(width: 32)
            }
        }
    }
}

/// A category's budget as a ring filled by what was spent.
private struct BudgetRing: View {
    @Environment(AppModel.self) private var app
    let category: CategoryBudget
    let currency: String

    var body: some View {
        let isOver = category.status == .over
        let color = switch category.status {
        case .over: Theme.destructive
        case .nearLimit: Theme.warning
        case .ok: Theme.success
        }
        let name = Labels.spendingCategory(category.categoryId, name: category.name)
        let formatter = app.formatter
        let spent = "\(formatter.amount(category.spent, currency: currency)) / \(formatter.amount(category.target, currency: currency))"
        VStack(spacing: 4) {
            ZStack {
                Circle().stroke(color.opacity(0.22), lineWidth: 4)
                Circle()
                    .trim(from: 0, to: max(0.0001, min(1, category.ratio.double)))
                    .stroke(color, style: StrokeStyle(lineWidth: 4, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                CategoryIcon(name: category.icon, size: 20)
                    .foregroundStyle(Color(stored: category.color) ?? color)
            }
            .frame(width: 52, height: 52)
            .padding(2)
            Text(verbatim: formatter.compactAmount(category.difference, currency: currency))
                .font(Theme.textXS.weight(.semibold))
                .foregroundStyle(Theme.foreground)
            Text(L10n.t(isOver ? "spending:budgetChart.overLower" : "spending:budgetChart.leftLower"))
                .textCase(.uppercase)
                .font(Theme.text2XS)
                .foregroundStyle(isOver ? Theme.destructive : Theme.mutedForeground)
        }
        .lineLimit(1)
        .frame(minWidth: 72)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(name)
        .accessibilityValue(spent)
        .help("\(name): \(spent)")
    }
}

/// Spending day by day over the budget's usual pace, with how far apart they
/// are at the end.
private struct BudgetPaceChart: View {
    let card: BudgetCard
    let color: Color
    let label: String
    @State private var labelWidth: CGFloat = 0

    var body: some View {
        GeometryReader { geometry in
            let spent = points(card.spentByDay, in: geometry.size)
            ZStack(alignment: .topLeading) {
                line(points(card.paceByDay, in: geometry.size))
                    .stroke(
                        Theme.mutedForeground.opacity(0.4),
                        style: StrokeStyle(lineWidth: 1.25, lineCap: .round, lineJoin: .round, dash: [3, 4])
                    )
                line(spent)
                    .stroke(color, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
                if let end = spent.last {
                    Circle()
                        .fill(Theme.card)
                        .strokeBorder(color, lineWidth: 2.5)
                        .frame(width: 10, height: 10)
                        .offset(x: end.x - 5, y: end.y - 5)
                    Text(verbatim: label)
                        .font(Theme.text2XS.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(Theme.card)
                        .lineLimit(1)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(Capsule().fill(color))
                        .fixedSize()
                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { labelWidth = $0 }
                        .offset(x: labelX(end.x, width: geometry.size.width), y: max(0, end.y - 28))
                }
            }
        }
        .environment(\.layoutDirection, .leftToRight)
        .accessibilityElement()
        .accessibilityLabel(L10n.t("spending:budgetChart.monthlyBudget"))
        .accessibilityValue(label)
    }

    /// Past the middle the badge grows back from the dot, to stay in the card.
    private func labelX(_ x: CGFloat, width: CGFloat) -> CGFloat {
        let start = x > width * 0.55 ? x - labelWidth - 6 : x - width * 0.04
        return min(max(0, start), max(0, width - labelWidth))
    }

    private func points(_ values: [Decimal], in size: CGSize) -> [CGPoint] {
        let top = max(card.target, card.spent).double * 1.05
        let height = size.height - 24 - 14
        return values.enumerated().map { index, value in
            CGPoint(
                x: size.width * CGFloat(index) / CGFloat(max(1, card.daysInMonth - 1)),
                y: 24 + (1 - value.double / max(top, .leastNonzeroMagnitude)) * height
            )
        }
    }

    private func line(_ points: [CGPoint]) -> Path {
        Path { path in path.addLines(points) }
    }
}
