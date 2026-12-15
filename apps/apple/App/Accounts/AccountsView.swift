import SwiftUI
import WealthfolioBridge
import WealthfolioKit

struct AccountsView: View {
    @Environment(AppModel.self) private var app
    @State private var model = AccountsModel()
    @State private var isCreating = false

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { accounts in
            List {
                Group {
                    if accounts.isEmpty {
                        ContentUnavailableView {
                            EmptyStateLabel(L10n.t("native:no_accounts_title"), icon: "ph-bank")
                        } description: {
                            Text(L10n.t("native:no_accounts_message"))
                        }
                    }
                    ForEach(model.groups) { group in
                        Section {
                            ForEach(group.accounts, id: \.id) { account in
                                NavigationLink {
                                    AccountDetailView(accountId: account.id)
                                } label: {
                                    AccountRow(account: account, value: model.values[account.id])
                                }
                            }
                        } header: {
                            if let title = group.title { ListSectionTitle(title) }
                        }
                    }
                    Toggle(L10n.t("native:show_archived"), isOn: $model.showsArchived)
                }
                .themeRows()
            }
        }
        .themePage()
        .navigationTitle(L10n.t("native:accounts"))
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    isCreating = true
                } label: {
                    Label(L10n.t("native:add_account"), ph: "ph-plus", size: 20)
                }
            }
        }
        .sheet(isPresented: $isCreating) {
            NavigationStack {
                AccountFormView(existing: nil) { _ in
                    app.noteLocalChange()
                }
            }
        }
        .task(id: TaskKey(version: app.dataVersion, archived: model.showsArchived)) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let archived: Bool
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

private struct AccountRow: View {
    let account: AccountRecord
    let value: CurrentAccountValue?

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(account.name).font(Theme.textBase.weight(.semibold))
                HStack(spacing: 6) {
                    Text(Labels.accountType(account.accountType))
                    if account.isArchived { Text(L10n.t("native:archived")) }
                }
                .font(Theme.textXS)
                .foregroundStyle(.secondary)
            }
            Spacer()
            AmountText(value: value?.totalValue, currency: account.currency)
        }
    }
}

struct AccountDetailView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    @State private var model: AccountDetailModel
    @State private var isEditing = false
    @State private var confirmsDelete = false
    @State private var deleteError: String?

    init(accountId: String) {
        _model = State(initialValue: AccountDetailModel(accountId: accountId))
    }

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { snapshot in
            List {
                Group {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            AmountText(value: snapshot.valuation.totalValue, currency: snapshot.valuation.baseCurrency)
                                .font(.system(size: 34, weight: .regular))
                                .tracking(-0.5)
                            GainText(
                                amount: snapshot.performance.gain,
                                percent: snapshot.performance.presentedReturn?.value,
                                currency: snapshot.performance.currency
                            )
                            .font(Theme.textSM)
                        }
                        PeriodPicker(period: $model.period)
                        ValueChart(
                            points: snapshot.history.chartPoints,
                            format: { app.formatter.compactAmount($0, currency: snapshot.valuation.baseCurrency) }
                        )
                    }
                    .listRowSeparator(.hidden)

                    Section {
                        LabeledContent(L10n.t("native:account_type"), value: Labels.accountType(snapshot.account.accountType))
                        LabeledContent(L10n.t("native:currency"), value: snapshot.account.currency)
                        LabeledContent(L10n.t("native:tracking_mode"), value: Labels.trackingMode(snapshot.account.trackingMode))
                        if let group = snapshot.account.group {
                            LabeledContent(L10n.t("native:group"), value: group)
                        }
                        if let last = snapshot.history.last {
                            LabeledContent(L10n.t("native:net_contribution")) {
                                AmountText(value: last.netContribution, currency: snapshot.valuation.baseCurrency)
                            }
                        }
                    }

                    Section {
                        if snapshot.recentActivities.isEmpty {
                            Text(L10n.t("native:no_activities_title")).foregroundStyle(.secondary)
                        }
                        ForEach(snapshot.recentActivities, id: \.id) { activity in
                            ActivityRow(activity: activity, timeZone: app.timeZone)
                        }
                    } header: {
                        ListSectionTitle(L10n.t("native:recent_activities"))
                    }

                    if let deleteError {
                        Section { Text(deleteError).foregroundStyle(Theme.destructive) }
                    }
                }
                .themeRows()
            }
            .themePage()
            .navigationTitle(snapshot.account.name)
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        Button { isEditing = true } label: { Label(L10n.t("native:edit"), ph: "ph-pencil", size: 20) }
                            .disabled(snapshot.account.isConnected)
                        Button(role: .destructive) {
                            confirmsDelete = true
                        } label: {
                            Label(L10n.t("native:delete"), ph: "ph-trash", size: 20)
                        }
                    } label: {
                        Label(L10n.t("native:edit"), ph: "ph-dots-three-circle", size: 22)
                    }
                }
            }
            .sheet(isPresented: $isEditing) {
                NavigationStack {
                    AccountFormView(existing: snapshot.account) { _ in
                        app.noteLocalChange()
                    }
                }
            }
            .confirmationDialog(
                L10n.t("native:delete_account_confirm"),
                isPresented: $confirmsDelete,
                titleVisibility: .visible
            ) {
                Button(L10n.t("native:delete"), role: .destructive) {
                    Task { await delete() }
                }
            }
        }
        .task(id: TaskKey(version: app.dataVersion, period: model.period)) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: ChartPeriod
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private func delete() async {
        guard let core = app.core else { return }
        do {
            try await core.deleteAccount(accountId: model.accountId)
            app.noteLocalChange()
            dismiss()
        } catch {
            deleteError = displayMessage(for: error)
        }
    }
}

struct AccountFormView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    @State private var model: AccountFormModel?
    let existing: AccountRecord?
    let onSaved: (AccountRecord) -> Void

    init(existing: AccountRecord?, onSaved: @escaping (AccountRecord) -> Void) {
        self.existing = existing
        self.onSaved = onSaved
    }

    var body: some View {
        Group {
            if let model {
                form(model)
            } else {
                ProgressView()
            }
        }
        .onAppear {
            if model == nil {
                model = AccountFormModel(existing: existing, baseCurrency: app.baseCurrency)
            }
        }
    }

    private func form(_ model: AccountFormModel) -> some View {
        @Bindable var model = model
        return Form {
            Section {
                TextField(L10n.t("native:name"), text: $model.name)
                Picker(L10n.t("native:account_type"), selection: $model.kind) {
                    ForEach(AccountKind.allCases) { kind in
                        Text(Labels.accountType(kind.rawValue)).tag(kind)
                    }
                }
                TextField(L10n.t("native:group"), text: $model.group)
                if model.isEditing {
                    LabeledContent(L10n.t("native:currency"), value: model.currency)
                } else {
                    CurrencyPicker(title: L10n.t("native:currency"), selection: $model.currency)
                }
                TextField(L10n.t("native:account_number"), text: $model.accountNumber)
            }
            Section {
                Picker(L10n.t("native:tracking_mode"), selection: $model.trackingMode) {
                    Text(Labels.trackingMode(.transactions)).tag(TrackingMode.transactions)
                    Text(Labels.trackingMode(.holdings)).tag(TrackingMode.holdings)
                }
                Toggle(L10n.t("native:default_account"), isOn: $model.isDefault)
                Toggle(L10n.t("native:active"), isOn: $model.isActive)
                Toggle(L10n.t("native:archived"), isOn: $model.isArchived)
            }
            if let message = model.errorMessage {
                Section { Text(message).foregroundStyle(Theme.destructive) }
            }
        }
        .themePage()
        .navigationTitle(model.isEditing ? L10n.t("native:edit") : L10n.t("native:add_account"))
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(L10n.t("native:cancel")) { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button(L10n.t("native:save")) {
                    Task {
                        guard let core = app.core, let saved = await model.save(core: core) else { return }
                        onSaved(saved)
                        dismiss()
                    }
                }
                .disabled(!model.canSave)
            }
        }
    }
}
