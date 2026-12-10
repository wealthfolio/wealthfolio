import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The web dashboard's accounts list (`accounts-summary.tsx`): grouped
/// accounts as one card each that opens to list them, then accounts without
/// a group; or every account on its own, switched by the button beside the
/// title.
struct DashboardAccountsSection: View {
    let snapshot: DashboardSnapshot
    @State private var grouped = true
    @State private var expanded: Set<String> = []

    private var baseCurrency: String { snapshot.valuation.baseCurrency }

    var body: some View {
        VStack(spacing: 10) {
            HStack {
                Text(L10n.t("dashboard:accounts"))
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                Spacer()
                Button {
                    withAnimation(.snappy) { grouped.toggle() }
                } label: {
                    PhIcon(grouped ? "ph-list-bullets" : "ph-stack", size: 16)
                        .foregroundStyle(Theme.mutedForeground)
                        .frame(width: 32, height: 28)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(grouped ? L10n.t("dashboard:switch_to_list_view") : L10n.t("dashboard:switch_to_group_view"))
                .accessibilityLabel(grouped ? L10n.t("dashboard:list_view") : L10n.t("dashboard:group_view"))
            }
            if grouped {
                ForEach(snapshot.groups) { group in
                    groupCard(group)
                }
                ForEach(snapshot.ungrouped) { row in
                    accountCard(row)
                }
            } else {
                ForEach(snapshot.accounts) { row in
                    accountCard(row)
                }
            }
        }
    }

    private func groupCard(_ group: DashboardAccountGroup) -> some View {
        let isExpanded = expanded.contains(group.name)
        return VStack(spacing: 0) {
            Button {
                withAnimation(.snappy) {
                    if isExpanded { expanded.remove(group.name) } else { expanded.insert(group.name) }
                }
            } label: {
                AccountSummaryRow(
                    name: group.name,
                    detail: L10n.plural("dashboard:accounts_count", count: group.accounts.count),
                    value: group.value.totalValue,
                    currency: group.value.baseCurrency,
                    performance: group.performance
                ) {
                    PhIcon("ph-caret-down", size: 13)
                        .foregroundStyle(Theme.mutedForeground)
                        .rotationEffect(.degrees(isExpanded ? 180 : 0))
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 16)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isExpanded ? .isSelected : [])

            if isExpanded {
                Divider().overlay(Theme.border)
                ForEach(group.accounts) { row in
                    NavigationLink {
                        AccountDetailView(accountId: row.account.id)
                    } label: {
                        accountRow(row)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    if row.id != group.accounts.last?.id {
                        Divider().overlay(Theme.border).padding(.leading, 20)
                    }
                }
            }
        }
        .card(padding: 0)
    }

    private func accountCard(_ row: DashboardAccountRow) -> some View {
        NavigationLink {
            AccountDetailView(accountId: row.account.id)
        } label: {
            accountRow(row)
                .card(padding: 0)
        }
        .buttonStyle(.plain)
    }

    /// An account in its own currency when that differs from the base, as
    /// the web shows it.
    private func accountRow(_ row: DashboardAccountRow) -> some View {
        let ownCurrency = row.value.map { $0.accountCurrency != baseCurrency } ?? false
        return AccountSummaryRow(
            name: row.account.name,
            detail: ownCurrency ? row.account.currency : baseCurrency,
            value: ownCurrency ? row.value?.totalValue : row.value?.totalValueBase,
            currency: ownCurrency ? row.account.currency : baseCurrency,
            performance: row.performance
        ) {
            PhIcon("ph-caret-right", size: 12)
                .foregroundStyle(Theme.mutedForeground.opacity(0.6))
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 16)
    }
}

/// Name and detail on the leading side; value and period gain on the
/// trailing side, then a chevron.
private struct AccountSummaryRow<Accessory: View>: View {
    let name: String
    let detail: String
    let value: Decimal?
    let currency: String
    let performance: PerformanceReport?
    @ViewBuilder let accessory: () -> Accessory

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: name)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                    .lineLimit(1)
                Text(verbatim: detail)
                    .font(.subheadline)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 4) {
                AmountText(value: value, currency: currency)
                    .font(.headline)
                    .foregroundStyle(Theme.foreground)
                GainText(
                    amount: performance?.gain,
                    percent: performance?.presentedReturn?.value,
                    currency: performance?.currency ?? currency,
                    showsCurrency: false
                )
                .font(.subheadline)
            }
            .layoutPriority(1)
            accessory()
                .frame(width: 16)
                .accessibilityHidden(true)
        }
    }
}
