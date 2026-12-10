import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Total value, period gain and return, value history, accounts.
struct DashboardView: View {
    @Environment(AppModel.self) private var app
    @State private var model = DashboardModel()

    var body: some View {
        content
            .navigationTitle(L10n.t("dashboard:title"))
            .toolbar {
                ToolbarItem(placement: .primaryAction) { PrivacyToggle() }
            }
            .refreshable { await app.refresh() }
            .task(id: TaskKey(version: app.dataVersion, period: model.period)) {
                guard let core = app.core else { return }
                await model.load(core: core)
            }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: ChartPeriod
    }

    @ViewBuilder private var content: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { snapshot in
            List {
                Section {
                    header(snapshot)
                    PeriodPicker(period: $model.period)
                    ValueChart(
                        points: snapshot.history.chartPoints,
                        format: { app.formatter.compactAmount($0, currency: snapshot.valuation.baseCurrency) }
                    )
                }
                .listRowSeparator(.hidden)

                if snapshot.accounts.isEmpty {
                    ContentUnavailableView {
                        Label(L10n.t("native:no_accounts_title"), systemImage: "building.columns")
                    } description: {
                        Text(L10n.t("native:no_accounts_message"))
                    } actions: {
                        NavigationLink(L10n.t("native:add_account")) { AccountsView() }
                    }
                } else {
                    Section(L10n.t("dashboard:accounts")) {
                        ForEach(snapshot.accounts) { row in
                            NavigationLink {
                                AccountDetailView(accountId: row.account.id)
                            } label: {
                                DashboardAccountRowView(row: row, baseCurrency: snapshot.valuation.baseCurrency)
                            }
                        }
                    }
                }
            }
        }
    }

    private func header(_ snapshot: DashboardSnapshot) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(L10n.t("dashboard:total_value"))
                .font(.subheadline)
                .foregroundStyle(.secondary)
            AmountText(value: snapshot.valuation.totalValue, currency: snapshot.valuation.baseCurrency)
                .font(.largeTitle.bold())
            GainText(
                amount: snapshot.performance.gain,
                percent: snapshot.performance.presentedReturn?.value,
                currency: snapshot.valuation.baseCurrency
            )
            .font(.subheadline)
            if snapshot.valuation.valueStatus != .complete {
                Label(L10n.t("native:incomplete_accounts"), systemImage: "exclamationmark.circle")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            if app.isUpdating {
                Label(L10n.t("native:syncing"), systemImage: "arrow.triangle.2.circlepath")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 4)
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

private struct DashboardAccountRowView: View {
    let row: DashboardAccountRow
    let baseCurrency: String

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.account.name).font(.headline)
                Text(Labels.accountType(row.account.accountType))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                AmountText(value: row.value?.totalValueBase, currency: baseCurrency)
                GainText(
                    amount: row.performance?.gain,
                    percent: row.performance?.presentedReturn?.value,
                    currency: row.performance?.currency ?? baseCurrency
                )
                .font(.caption)
            }
        }
    }
}
