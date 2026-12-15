import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The accounts list (`accounts-summary.tsx`): grouped accounts as one card
/// each that opens to list them, then accounts without a group; or every
/// account on its own, switched by the button beside the title.
struct DashboardAccounts: View {
    @Environment(AppModel.self) private var app
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.colorScheme) private var colorScheme
    let model: InvestmentsModel
    let period: PortfolioPeriod
    @AppStorage("dashboard-accounts-grouped") private var grouped = true
    @State private var expanded: Set<String> = []

    var body: some View {
        VStack(spacing: 10) {
            CardTitle(L10n.t("dashboard:accounts")) {
                if model.valuation.value != nil { groupToggle }
            }
            if let message = model.returns.errorMessage {
                PartError(
                    title: L10n.t("dashboard:summary.failed_to_load_performance"),
                    message: "\(message)\n\(L10n.t("dashboard:summary.values_without_returns"))"
                ) { app.noteLocalChange() }
            }
            if let valuation = model.valuation.value {
                VStack(spacing: sizeClass == .compact ? 8 : 12) { list(AccountList(valuation)) }
            } else if let message = model.valuation.errorMessage {
                PartError(title: L10n.t("dashboard:summary.failed_to_load"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: 140)
                    .glassCard()
            }
        }
        .opacity(model.valuation.isStale ? 0.5 : 1)
        .task(id: TaskKey(version: app.dataVersion, period: period, request: request)) {
            guard let core = app.core, let request else { return }
            await model.returns.load(request, period: period, version: app.dataVersion, core: core)
        }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: PortfolioPeriod
        let request: AccountReturnsModel.Request?
    }

    /// The returns the rows on screen need: an account inside a closed group
    /// waits until the group opens.
    private var request: AccountReturnsModel.Request? {
        guard let valuation = model.valuation.value else { return nil }
        let list = AccountList(valuation)
        guard grouped else {
            return .init(accountIds: Set(list.all.map(\.id)), groups: [])
        }
        let nested = list.groups.filter { expanded.contains($0.name) }.flatMap(\.rows)
        return .init(
            accountIds: Set((list.ungrouped + nested).map(\.id)),
            groups: Set(list.groups.map(\.value.accountIds))
        )
    }

    private var groupToggle: some View {
        Button {
            withAnimation(reduceMotion ? nil : .snappy) { grouped.toggle() }
        } label: {
            PhIcon(grouped ? "ph-list-collapse" : "ph-group", size: 16)
                .foregroundStyle(Theme.mutedForeground)
                .frame(width: 36, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(grouped ? L10n.t("dashboard:switch_to_list_view") : L10n.t("dashboard:switch_to_group_view"))
        .accessibilityLabel(grouped ? L10n.t("dashboard:switch_to_list_view") : L10n.t("dashboard:switch_to_group_view"))
        .sensoryFeedback(.selection, trigger: grouped)
    }

    @ViewBuilder private func list(_ list: AccountList) -> some View {
        if list.all.isEmpty {
            empty
        } else if grouped {
            ForEach(list.groups, id: \.name) { groupCard($0) }
            ForEach(list.ungrouped) { accountCard($0) }
        } else {
            ForEach(list.all) { accountCard($0) }
        }
    }

    private var empty: some View {
        VStack(spacing: 8) {
            if model.portfolioId == nil {
                Text(L10n.t("dashboard:no_accounts_found"))
                    .font(Theme.textSM)
                    .foregroundStyle(Theme.foreground)
                NavigationLink(L10n.t("dashboard:add_first_account")) { AccountsView() }
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground)
            } else {
                Text(L10n.t("dashboard:portfolio_filter.empty"))
                    .font(Theme.textSM)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity, minHeight: 80)
        .padding(inset)
        .glassCard()
    }

    private func groupCard(_ group: AccountList.Group) -> some View {
        let isExpanded = expanded.contains(group.name)
        let report = model.returns.groups[group.value.accountIds]
        return VStack(spacing: 0) {
            Button {
                withAnimation(reduceMotion ? nil : .snappy) {
                    if isExpanded { expanded.remove(group.name) } else { expanded.insert(group.name) }
                }
            } label: {
                AccountSummaryRow(
                    icon: groupIcon(group),
                    name: group.name,
                    detail: L10n.plural("dashboard:accounts_count", count: group.rows.count),
                    value: group.value.valueStatus == .complete ? group.value.totalValue : nil,
                    currency: app.baseCurrency,
                    gain: report?.gain,
                    presented: report?.presentedReturn,
                    isLoading: report == nil && model.returns.errorMessage == nil,
                    isNested: false,
                    warning: warning(
                        report, value: group.value.totalValue,
                        tracksHoldings: group.rows.allSatisfy { $0.account.trackingMode == .holdings }
                    )
                ) {
                    PhIcon("ph-caret-down", size: 14)
                        .foregroundStyle(Theme.mutedForeground)
                        .rotationEffect(.degrees(isExpanded ? 180 : 0))
                }
                .padding(.horizontal, inset)
                .padding(.vertical, 16)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(L10n.t(isExpanded ? "native:expanded" : "native:collapsed"))

            if isExpanded {
                VStack(spacing: 0) {
                    ForEach(group.rows) { row in
                        NavigationLink {
                            AccountDetailView(accountId: row.account.id)
                        } label: {
                            accountRow(row, isNested: true)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        if row.id != group.rows.last?.id {
                            Hairline().padding(.horizontal, 12)
                        }
                    }
                }
                // Lighter than the glass in light, darker in dark, so the
                // lines between and inside its rows still show.
                .background(
                    colorScheme == .dark ? Color.black.opacity(0.25) : Theme.card.opacity(0.6),
                    in: RoundedRectangle(cornerRadius: GlassCardSurface.radius - Self.wellMargin, style: .continuous)
                )
                .padding([.horizontal, .bottom], Self.wellMargin)
            }
        }
        .glassCard()
    }

    /// The card's side padding, clear of its round corners.
    private var inset: CGFloat { sizeClass == .compact ? 16 : 20 }

    /// How far an open group's accounts sit inside its card.
    private static let wellMargin: CGFloat = 6

    /// A group of one type of account wears that type's icon.
    private func groupIcon(_ group: AccountList.Group) -> String {
        let types = Set(group.rows.map(\.account.accountType))
        return types.count == 1 ? AccountTypeIcon.name(types.first ?? "") : "ph-group"
    }

    private func accountCard(_ row: AccountList.Row) -> some View {
        NavigationLink {
            AccountDetailView(accountId: row.account.id)
        } label: {
            accountRow(row, isNested: false)
                .padding(.horizontal, inset)
                .padding(.vertical, 16)
                .glassCard()
        }
        .buttonStyle(.plain)
    }

    /// An account in its own currency when that differs from the base.
    private func accountRow(_ row: AccountList.Row, isNested: Bool) -> some View {
        let value = row.value
        let usesOwnCurrency = row.account.currency != app.baseCurrency
        let report = model.returns.accounts[row.id]
        return AccountSummaryRow(
            icon: isNested ? nil : AccountTypeIcon.name(row.account.accountType),
            name: row.account.name,
            detail: usesOwnCurrency ? row.account.currency : app.baseCurrency,
            value: usesOwnCurrency
                ? value.flatMap { $0.accountValueStatus == .complete ? $0.totalValue : nil }
                : value.flatMap { $0.valueStatus == .complete ? $0.totalValueBase : nil },
            currency: usesOwnCurrency ? row.account.currency : app.baseCurrency,
            gain: usesOwnCurrency
                ? report?.gain.flatMap { gain in value.flatMap { baseAmountInAccountCurrency(amount: gain, value: $0) } }
                : report?.gain,
            presented: report?.presentedReturn,
            isLoading: report == nil && model.returns.errorMessage == nil,
            isNested: isNested,
            warning: warning(
                report, value: value?.totalValueBase ?? 0, tracksHoldings: row.account.trackingMode == .holdings
            )
        ) {
            PhIcon("ph-caret-right", size: isNested ? 12 : 14)
                .foregroundStyle(Theme.mutedForeground)
        }
    }

    /// There is a gain but no return to go with it.
    private func warning(_ report: PerformanceReport?, value: Decimal, tracksHoldings: Bool) -> String? {
        guard let report, value > 0, report.presentedReturn == nil, let gain = report.gain, gain != 0 else { return nil }
        return L10n.t(
            tracksHoldings
                ? "dashboard:summary.return_unavailable_holdings"
                : "dashboard:summary.return_unavailable_activity"
        )
    }
}

/// The accounts in the order the list shows them, largest first.
private struct AccountList {
    struct Row: Identifiable {
        let account: AccountRecord
        let value: CurrentAccountValue?
        var id: String { account.id }
    }

    struct Group {
        let name: String
        let value: AccountGroupValue
        let rows: [Row]
    }

    let all: [Row]
    let groups: [Group]
    let ungrouped: [Row]

    init(_ dashboard: DashboardValuation) {
        let values = Dictionary(dashboard.valuation.accounts.map { ($0.accountId, $0) }) { $1 }
        let rows = dashboard.accounts
            .filter(\.isActive)
            .map { Row(account: $0, value: values[$0.id]) }
            .sorted { ($0.value?.totalValueBase ?? 0) > ($1.value?.totalValueBase ?? 0) }
        all = rows
        groups = dashboard.groups.compactMap { group in
            let members = rows.filter { $0.account.group == group.name }
            return members.isEmpty ? nil : Group(name: group.name, value: group, rows: members)
        }
        let grouped = Set(groups.map(\.name))
        ungrouped = rows.filter { !grouped.contains($0.account.group ?? "") }
    }
}

/// A card's icon, then name and detail on the leading side; value and period
/// gain on the trailing side, then a chevron. A long name takes a second line
/// rather than being cut. The two sides stack when the text is large. An
/// account inside a group has no icon and is set a step smaller and lighter
/// than its group.
private struct AccountSummaryRow<Accessory: View>: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.dynamicTypeSize) private var typeSize
    let icon: String?
    let name: String
    let detail: String
    let value: Decimal?
    let currency: String
    let gain: Decimal?
    let presented: PresentedReturn?
    let isLoading: Bool
    let isNested: Bool
    let warning: String?
    @ViewBuilder let accessory: () -> Accessory

    var body: some View {
        let isStacked = typeSize.isAccessibilitySize
        let titleFont = isNested ? Theme.textSM.weight(.medium) : Theme.textBase.weight(.semibold)
        // The second line is two steps under the first, so names and totals lead.
        let detailFont = isNested ? Theme.textXS : Theme.textNote
        // Names and amounts sit a little tighter, as headings do on the web.
        let tightening: CGFloat = isNested ? -0.1 : -0.3
        HStack(spacing: 0) {
            if let icon {
                PhIcon(icon, size: 18)
                    .foregroundStyle(Theme.mutedForeground)
                    .frame(width: 36, height: 36)
                    .background(Theme.foreground.opacity(0.06), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .padding(.trailing, 12)
                    .accessibilityHidden(true)
            }
            let layout = isStacked
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
                : AnyLayout(HStackLayout(spacing: 0))
            layout {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(verbatim: name)
                            .font(titleFont)
                            .tracking(tightening)
                            .foregroundStyle(Theme.foreground)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                        if let warning {
                            Circle()
                                .fill(Theme.warning)
                                .frame(width: 8, height: 8)
                                .help(warning)
                                .accessibilityLabel(warning)
                        }
                    }
                    Text(verbatim: detail)
                        .font(detailFont)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                }
                if !isStacked { Spacer(minLength: 10) }
                VStack(alignment: isStacked ? .leading : .trailing, spacing: 3) {
                    if let value {
                        AmountText(value: value, currency: currency)
                            .font(titleFont)
                            .tracking(tightening)
                            .foregroundStyle(Theme.foreground)
                        period
                            .font(detailFont.weight(.medium))
                    } else {
                        Text(L10n.t("performance:not_available"))
                            .font(titleFont)
                            .foregroundStyle(Theme.foreground)
                    }
                }
                .layoutPriority(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            accessory()
                .frame(width: 14)
                .padding(.leading, 8)
                .accessibilityHidden(true)
        }
        .frame(minHeight: isNested ? nil : sizeClass == .compact ? 48 : 54)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var period: some View {
        // A gain of nothing says nothing on a card of its own.
        let isZero = (gain ?? 0) == 0 && presented?.value == 0
        if isLoading {
            FigurePlaceholder(width: 100, height: 14)
        } else if let presented, isNested || !isZero {
            HStack(spacing: 6) {
                GainText(amount: gain, percent: presented.value, currency: currency, showsCurrency: false)
                if presented.isFallback {
                    Text(Labels.returnShortName(presented.method))
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                        .accessibilityLabel(Labels.returnName(presented.method))
                }
            }
        } else if isNested {
            Text(verbatim: "–").foregroundStyle(Theme.mutedForeground)
        }
    }
}
