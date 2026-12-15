import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Net worth with its change over the period and its history, then what it is
/// made of, how fast it moves and what needs a look
/// (`pages/net-worth/net-worth-content.tsx`).
struct NetWorthPage: View {
    @Environment(AppModel.self) private var app
    let model: NetWorthModel
    let periods: DashboardPeriodModel

    var body: some View {
        let period = periods.netWorth
        DashboardScroll { layout in
            NetWorthHeader(model: model, periods: periods, isWide: layout.isRoomy)
        } content: { layout in
            DashboardBody(color: Theme.netWorth, layout: layout, gap: 22) {
                DashboardChartView(
                    series: model.period.value?.series,
                    isStale: model.period.isStale,
                    errorMessage: model.period.errorMessage,
                    title: L10n.t("dashboard:tabs.net_worth"),
                    color: Theme.netWorth
                ) { app.formatter.amount($0, currency: currency) }
            } periods: {
                PortfolioPeriodBar(periods: periods, period: period, isWide: layout.isRoomy)
            } content: {
                DashboardColumns(layout: layout, side: layout.thirdWidth) {
                    NetWorthBreakdown(model: model, period: period)
                } trailing: {
                    let history = model.period.value?.history
                    let name = app.formatter.periodName(period.label)
                    if let pace = history?.pace {
                        PaceCard(pace: pace, currency: currency, period: name)
                    }
                    if let momentum = history?.momentum {
                        MomentumCard(momentum: momentum, currency: currency, period: app.formatter.periodCode(period.label))
                    }
                    NetWorthAttention(model: model)
                }
            }
        }
    }

    private var currency: String { model.summary.value?.currency ?? app.baseCurrency }
}

private struct NetWorthHeader: View {
    @Environment(AppModel.self) private var app
    let model: NetWorthModel
    let periods: DashboardPeriodModel
    let isWide: Bool

    var body: some View {
        let period = periods.netWorth
        let name = app.formatter.periodName(period.label)
        DashboardHeader(
            caption: "\(L10n.t("dashboard:tabs.net_worth")) · \(name)",
            note: period.isHistorical ? L10n.t("common:currentValue") : nil,
            earlier: period.earlier,
            later: period.later,
            step: { periods.select($0, on: period) }
        ) {
            if let summary = model.summary.value, summary.valueStatus == .complete {
                HeroAmount(value: summary.netWorth, currency: summary.currency, style: isWide ? .whole : .compact)
            } else if model.summary.isWaiting {
                FigurePlaceholder(width: 170, height: 34)
            } else {
                Text(L10n.t("performance:not_available"))
                    .font(Theme.textDisplay.weight(.regular))
                    .foregroundStyle(Theme.mutedForeground)
            }
        } detail: {
            if model.period.isWaiting {
                FigurePlaceholder(width: 170)
            } else {
                WrappingRow(spacing: 32) {
                    if let change = model.period.value?.history.change {
                        GainText(amount: change.amount, percent: nil, currency: app.baseCurrency, showsCurrency: false)
                        if let ratio = change.ratio {
                            GainText(amount: nil, percent: ratio, currency: app.baseCurrency, rollsPercent: true)
                        }
                    } else {
                        Text(L10n.t("performance:not_available")).foregroundStyle(Theme.mutedForeground)
                    }
                    if period.isHistorical {
                        Text(L10n.t("insights:networth.breakdown_table.change_over", name))
                            .foregroundStyle(Theme.mutedForeground)
                    }
                }
                .opacity(model.period.isStale ? 0.5 : 1)
            }
        }
    }
}

/// Monthly pace and what drove it (`velocity-card.tsx`).
private struct PaceCard: View {
    @Environment(AppModel.self) private var app
    let pace: NetWorthPace
    let currency: String
    let period: String

    var body: some View {
        let formatter = app.formatter
        VStack(spacing: 10) {
            CardTitle(L10n.t("insights:networth.velocity.monthly_pace")) { CardNote(period) }
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(verbatim: formatter.compactAmount(pace.perMonth, currency: currency, signed: true))
                        .font(Theme.text2XL.weight(.bold))
                        .monospacedDigit()
                        .foregroundStyle(GainText.color(for: pace.perMonth))
                    Text(L10n.t("insights:networth.velocity.per_month"))
                        .font(Theme.textSM)
                        .foregroundStyle(Theme.mutedForeground)
                }
                Text(verbatim: summary)
                    .font(Theme.textXS)
                    .monospacedDigit()
                    .foregroundStyle(Theme.mutedForeground)
                if !pace.drivers.isEmpty {
                    CardNote(L10n.t("insights:networth.velocity.drivers_of_change"), weight: .semibold)
                        .padding(.top, 16)
                        .padding(.bottom, 6)
                    drivers
                }
            }
            .dashboardCard()
        }
    }

    private var summary: String {
        let formatter = app.formatter
        let change = formatter.compactAmount(pace.change, currency: currency, signed: true)
        let since = L10n.t(
            "insights:networth.velocity.since",
            formatter.date(CalendarDay(pace.startDate))
        )
        let trailing = pace.trailingYearMultiple.map {
            L10n.t("insights:networth.velocity.trailing_pace", formatter.multiple($0))
        }
        return "\(change) \(since)\(trailing ?? "")"
    }

    @ViewBuilder private var drivers: some View {
        if pace.drivers.count == 1 {
            // It is the whole change; repeating the headline adds nothing.
            HStack {
                Text(name(pace.drivers[0])).foregroundStyle(Theme.foreground.opacity(0.8))
                Spacer()
                Text(app.formatter.percent(1, signed: false, digits: 0)).foregroundStyle(Theme.mutedForeground)
            }
            .font(Theme.textXS)
        } else {
            let largest = pace.drivers.map { abs($0.amount) }.max() ?? 1
            VStack(spacing: 16) {
                ForEach(Array(pace.drivers.enumerated()), id: \.offset) { _, driver in
                    VStack(spacing: 6) {
                        HStack(alignment: .firstTextBaseline) {
                            Text(name(driver))
                                .font(Theme.textXS)
                                .foregroundStyle(Theme.foreground.opacity(0.8))
                            Spacer(minLength: 12)
                            Text(verbatim: app.formatter.compactNumber(driver.perMonth, signed: true))
                                .font(Theme.textSM.weight(.medium))
                                .monospacedDigit()
                                .foregroundStyle(Theme.foreground)
                        }
                        ProportionBar(
                            share: abs(driver.amount).double / max(largest.double, .leastNonzeroMagnitude),
                            color: GainText.color(for: driver.amount).opacity(0.6),
                            height: 4
                        )
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    private func name(_ driver: PaceDriver) -> String {
        let isLoss = driver.amount < 0
        let key = switch driver.kind {
        case .investments: isLoss ? "investment_losses" : "investment_gains"
        case .otherAssets: "other_assets"
        case .contributions: isLoss ? "withdrawals" : "contributions"
        case .debt: isLoss ? "debt_added" : "debt_paid_down"
        }
        return L10n.t("insights:networth.velocity.\(key)")
    }
}

/// The small uppercase note beside a card's title, and the label of a part
/// inside a card, a little heavier.
struct CardNote: View {
    let text: String
    let font: Font
    let weight: Font.Weight

    init(_ text: String, font: Font = Theme.textXS, weight: Font.Weight = .medium) {
        self.text = text
        self.font = font
        self.weight = weight
    }

    var body: some View {
        Text(verbatim: text)
            .textCase(.uppercase)
            .font(font.weight(weight))
            .tracking(0.3)
            .foregroundStyle(Theme.mutedForeground.opacity(0.7))
            .lineLimit(1)
    }
}

/// This period against the one before, month by month (`momentum-card.tsx`).
private struct MomentumCard: View {
    @Environment(AppModel.self) private var app
    let momentum: NetWorthMomentum
    let currency: String
    let period: String

    var body: some View {
        let formatter = app.formatter
        VStack(spacing: 10) {
            CardTitle(L10n.t("insights:networth.momentum.title")) {
                CardNote(momentum.aheadBy == nil
                    ? L10n.t("insights:networth.momentum.all_time")
                    : L10n.t("insights:networth.momentum.vs_prior", period))
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: formatter.compactAmount(momentum.change, currency: currency, signed: true))
                    .font(Theme.text2XL.weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(GainText.color(for: momentum.change))
                if let aheadBy = momentum.aheadBy {
                    let lead = L10n.t(aheadBy >= 0
                        ? "insights:networth.momentum.beat_prior" : "insights:networth.momentum.behind_prior")
                    let amount = Text(verbatim: formatter.compactAmount(abs(aheadBy), currency: currency))
                        .fontWeight(.semibold)
                        .foregroundStyle(GainText.color(for: aheadBy))
                    Text("\(Text(verbatim: lead))\(amount)")
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                }
                if momentum.months.count > 1 {
                    bars
                        .frame(height: 64)
                        .padding(.top, 14)
                    HStack {
                        Text(verbatim: formatter.monthName(momentum.months[0].month, short: true))
                        Spacer()
                        Text(L10n.t("insights:networth.momentum.now"))
                    }
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground.opacity(0.7))
                    .padding(.top, 4)
                }
            }
            .dashboardCard()
        }
    }

    /// Gains rise from the zero line and losses fall from it, each side as
    /// tall as its largest month.
    private var bars: some View {
        let up = momentum.months.map { max(0, $0.amount.double) }.max() ?? 0
        let down = momentum.months.map { max(0, -$0.amount.double) }.max() ?? 0
        let swing = max(up + down, .leastNonzeroMagnitude)
        return GeometryReader { geometry in
            let zero = geometry.size.height * up / swing
            ZStack(alignment: .topLeading) {
                if down > 0 {
                    Rectangle().fill(Theme.border).frame(height: 1).offset(y: zero)
                }
                HStack(alignment: .top, spacing: 4) {
                    ForEach(momentum.months, id: \.month) { month in
                        let amount = month.amount.double
                        let side = amount >= 0 ? zero : geometry.size.height - zero
                        let height = amount == 0 ? 0 : side * max(0.08, abs(amount) / max(amount >= 0 ? up : down, .leastNonzeroMagnitude))
                        Rectangle()
                            .fill(month.isCurrent
                                ? GainText.color(for: month.amount).opacity(0.6)
                                : Theme.mutedForeground.opacity(0.35))
                            .clipShape(.rect(cornerRadius: 2))
                            .frame(height: height)
                            .offset(y: amount >= 0 ? zero - height : zero)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                            .accessibilityElement()
                            .accessibilityLabel(app.formatter.monthName(month.month))
                            .accessibilityValue(app.formatter.compactAmount(month.amount, currency: currency, signed: true))
                            .help("\(app.formatter.monthName(month.month, short: true)): \(app.formatter.compactAmount(month.amount, currency: currency, signed: true))")
                    }
                }
            }
        }
    }
}

/// Missing rates, values left to age, and mortgages without their property
/// (`net-worth-attention.tsx`). Updating a value and adding a property need
/// screens this app does not have, so those rows only say what is wrong.
private struct NetWorthAttention: View {
    @Environment(AppModel.self) private var app
    let model: NetWorthModel
    @State private var linkError: String?
    @State private var isLinking = false

    var body: some View {
        if let summary = model.summary.value {
            let pairs = rates(summary)
            let isIncomplete = summary.valueStatus != .complete || model.period.value?.history.isComplete == false
            let unlinked = model.mortgages.value?.unlinked ?? []
            if isIncomplete || !pairs.isEmpty || !summary.staleAssets.isEmpty || !unlinked.isEmpty {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 8) {
                        PhIcon("ph-warning-circle", size: 16)
                            .foregroundStyle(Theme.warning)
                            .padding(6)
                            .background(Circle().fill(Theme.warning.opacity(0.15)))
                            .accessibilityHidden(true)
                        Text(L10n.t("insights:networth.attention.title"))
                            .font(Theme.textSM.weight(.semibold))
                            .foregroundStyle(Theme.foreground)
                            .accessibilityAddTraits(.isHeader)
                    }
                    if !pairs.isEmpty {
                        ForEach(pairs, id: \.self) { pair in
                            Text(verbatim: "\(L10n.t("insights:networth.attention.missing_fx")) \(pair)")
                        }
                    } else if isIncomplete {
                        Text(L10n.t("native:incomplete_valuation"))
                    }
                    if !summary.staleAssets.isEmpty { stale(summary.staleAssets) }
                    ForEach(unlinked, id: \.id) { link($0) }
                    if let linkError {
                        Text(verbatim: linkError).foregroundStyle(Theme.destructive)
                    }
                }
                .font(Theme.textXS)
                .foregroundStyle(Theme.foreground)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(16)
                .background(
                    RoundedRectangle(cornerRadius: Theme.cardRadius, style: .continuous)
                        .fill(Theme.card)
                        .overlay {
                            RoundedRectangle(cornerRadius: Theme.cardRadius, style: .continuous)
                                .fill(Theme.warning.opacity(0.08))
                                .strokeBorder(Theme.warning.opacity(0.25), lineWidth: 0.5)
                        }
                )
            }
        }
    }

    private func rates(_ summary: NetWorthSummary) -> [String] {
        let missing = summary.missingRates + (model.period.value?.history.missingRates ?? [])
        return Set(missing.map { "\($0.from) → \($0.to)" }).sorted()
    }

    private func stale(_ assets: [StaleValuation]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L10n.t("insights:networth.not_updated_over_90_days"))
                .foregroundStyle(Theme.mutedForeground)
            ForEach(assets, id: \.assetId) { asset in
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: asset.name ?? asset.assetId).fontWeight(.medium)
                    Spacer(minLength: 8)
                    Text(L10n.plural("insights:networth.days_ago", count: Int(asset.days)))
                        .foregroundStyle(Theme.mutedForeground)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    @ViewBuilder private func link(_ mortgage: NamedAsset) -> some View {
        let properties = model.mortgages.value?.properties ?? []
        let title = L10n.t("insights:networth.attention.link_property", mortgage.name)
        if !properties.isEmpty {
            Menu {
                Section(L10n.t("insights:networth.attention.link_explanation")) {
                    ForEach(properties, id: \.id) { property in
                        Button(property.name) { save(mortgage, property) }
                    }
                }
            } label: {
                HStack(spacing: 4) {
                    PhIcon("ph-link", size: 14)
                    Text(verbatim: title).underline()
                }
                .frame(minHeight: 32)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(isLinking)
        }
    }

    private func save(_ mortgage: NamedAsset, _ property: NamedAsset) {
        guard let core = app.core else { return }
        isLinking = true
        Task {
            do {
                try await core.linkMortgage(liabilityId: mortgage.id, propertyId: property.id)
                linkError = nil
                app.noteLocalChange()
            } catch {
                linkError = displayMessage(for: error)
            }
            isLinking = false
        }
    }
}
