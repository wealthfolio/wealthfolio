import SwiftUI
import WealthfolioBridge
import WealthfolioKit

struct ActivitiesView: View {
    @Environment(AppModel.self) private var app
    @State private var model = ActivitiesModel()
    @State private var editing: EditTarget?
    @State private var pendingDelete: ActivityRecord?

    /// The sheet: a new activity or an existing one.
    struct EditTarget: Identifiable {
        let activity: ActivityRecord?
        var id: String { activity?.id ?? "new" }
    }

    var body: some View {
        @Bindable var model = model
        List {
            Group {
                if let message = model.errorMessage {
                    Text(message).foregroundStyle(Theme.destructive)
                }
                if model.activities.isEmpty, !model.isLoading {
                    ContentUnavailableView {
                        EmptyStateLabel(L10n.t("native:no_activities_title"), icon: "ph-list-bullets")
                    }
                }
                ForEach(model.activities, id: \.id) { activity in
                    Button {
                        editing = EditTarget(activity: activity)
                    } label: {
                        ActivityRow(activity: activity, timeZone: app.timeZone)
                    }
                    .foregroundStyle(.primary)
                    // The form would save other types (transfers, splits…) as a
                    // different type; they are edited on desktop.
                    .disabled(ActivityKind(rawValue: activity.activityType) == nil)
                    .swipeActions {
                        Button(role: .destructive) {
                            pendingDelete = activity
                        } label: {
                            Label(L10n.t("native:delete"), ph: "ph-trash", size: 20)
                        }
                    }
                    .onAppear {
                        if activity.id == model.activities.last?.id {
                            Task {
                                guard let core = app.core else { return }
                                await model.loadMore(core: core)
                            }
                        }
                    }
                }
                if model.isLoading {
                    ProgressView().frame(maxWidth: .infinity)
                }
            }
            .themeRows()
        }
        .searchable(text: $model.keyword, prompt: L10n.t("native:search_activities"))
        .themePage()
        .navigationTitle(L10n.t("native:tab.activities"))
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    editing = EditTarget(activity: nil)
                } label: {
                    Label(L10n.t("native:add_activity"), ph: "ph-plus", size: 20)
                }
            }
        }
        .sheet(item: $editing) { target in
            NavigationStack {
                ActivityFormView(existing: target.activity) {
                    app.noteLocalChange()
                }
            }
        }
        .confirmationDialog(
            L10n.t("native:delete_activity_confirm"),
            isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }),
            titleVisibility: .visible
        ) {
            Button(L10n.t("native:delete"), role: .destructive) {
                guard let activity = pendingDelete, let core = app.core else { return }
                Task {
                    if await model.delete(activity, core: core) {
                        app.noteLocalChange()
                    }
                }
            }
        }
        .refreshable {
            guard let core = app.core else { return }
            await model.reload(core: core)
        }
        // Reload on data changes and, debounced, on search input.
        .task(id: TaskKey(version: app.dataVersion, keyword: model.keyword)) {
            if !model.activities.isEmpty {
                try? await Task.sleep(for: .milliseconds(300))
            }
            guard !Task.isCancelled, let core = app.core else { return }
            await model.reload(core: core)
        }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let keyword: String
    }
}

struct ActivityFormView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    @State private var model: ActivityFormModel?
    @State private var accounts: [AccountRecord] = []
    let existing: ActivityRecord?
    let onSaved: () -> Void

    var body: some View {
        Group {
            if let model {
                form(model)
            } else {
                ProgressView()
            }
        }
        .task {
            guard model == nil, let core = app.core else { return }
            accounts = (try? await core.listAccounts(includeArchived: false)) ?? []
            let defaultAccount = accounts.first(where: \.isDefault) ?? accounts.first
            let form = ActivityFormModel(existing: existing, defaultAccount: defaultAccount, timeZone: app.timeZone)
            await form.loadTotal(core: core, timeZone: app.timeZone)
            model = form
        }
    }

    private func form(_ model: ActivityFormModel) -> some View {
        @Bindable var model = model
        return Form {
            Section {
                Picker(L10n.t("native:activity_type"), selection: $model.kind) {
                    ForEach(ActivityKind.allCases) { kind in
                        Text(Labels.activityType(kind.rawValue)).tag(kind)
                    }
                }
                Picker(L10n.t("native:account"), selection: $model.accountId) {
                    ForEach(accounts, id: \.id) { account in
                        Text(account.name).tag(account.id)
                    }
                }
                DatePicker(L10n.t("native:date"), selection: $model.date, displayedComponents: .date)
                    .environment(\.timeZone, app.timeZone)
            }

            if model.kind.needsAsset {
                Section(L10n.t("native:asset")) {
                    if let label = model.assetLabel {
                        LabeledContent(L10n.t("native:asset"), value: label)
                    }
                    TextField(L10n.t("native:search_symbol"), text: $model.symbolQuery)
                        .autocorrectionDisabled()
                    if model.isSearching { ProgressView() }
                    ForEach(model.symbolMatches, id: \.self) { match in
                        Button {
                            model.choose(match)
                        } label: {
                            VStack(alignment: .leading) {
                                Text(verbatim: match.symbol).font(Theme.textBase.weight(.semibold))
                                Text(verbatim: [match.name, match.exchange].filter { !$0.isEmpty }.joined(separator: " · "))
                                    .font(Theme.textXS)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .foregroundStyle(.primary)
                    }
                }
            }

            Section {
                if model.kind.isTrade {
                    DecimalField(L10n.t("native:quantity"), value: $model.quantity)
                    DecimalField(L10n.t("native:unit_price"), value: $model.unitPrice)
                } else {
                    DecimalField(L10n.t("native:amount"), value: $model.amount)
                }
                DecimalField(L10n.t("native:fee"), value: $model.fee)
                if model.showsTotal {
                    totalRows(model)
                }
                CurrencyPicker(title: L10n.t("native:currency"), selection: $model.currency)
                TextField(L10n.t("native:notes"), text: $model.notes, axis: .vertical)
            }

            if let message = model.errorMessage {
                Section { Text(message).foregroundStyle(Theme.destructive) }
            }
        }
        .themePage()
        .navigationTitle(model.isEditing ? L10n.t("native:edit") : L10n.t("native:add_activity"))
        .task(id: model.symbolQuery) {
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled, let core = app.core else { return }
            await model.searchSymbols(core: core)
        }
        .task(id: model.totalInputs) {
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled, let core = app.core else { return }
            await model.updateCalculatedTotal(core: core, timeZone: app.timeZone)
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(L10n.t("native:cancel")) { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button(L10n.t("native:save")) {
                    Task {
                        guard let core = app.core else { return }
                        if await model.save(core: core, timeZone: app.timeZone) {
                            onSaved()
                            dismiss()
                        }
                    }
                }
                .disabled(!model.canSave)
            }
        }
        .sensoryFeedback(.error, trigger: model.errorMessage)
    }

    /// The trade's total: the user's own, which stays until they drop it, or
    /// the calculated one.
    @ViewBuilder
    private func totalRows(_ model: ActivityFormModel) -> some View {
        @Bindable var model = model
        let title = L10n.t(model.kind == .buy ? "activity:form.total_debit" : "activity:form.total_credit")
        let calculated = app.formatter.amount(model.calculatedTotal, currency: model.currency)
        if model.hasCustomTotal {
            DecimalField(title, value: $model.amount)
            if model.calculatedTotal != nil {
                Button(L10n.t("activity:form.use_calculated_total", calculated)) {
                    model.hasCustomTotal = false
                }
            }
        } else {
            LabeledContent(title, value: calculated)
        }
        if model.needsReview {
            Label(L10n.t("activity:detail.needs_review"), ph: "ph-warning-circle", size: 16)
                .font(Theme.textSM)
                .foregroundStyle(Theme.mutedForeground)
        }
    }
}

/// A decimal text field that keeps exact `Decimal` values (no Double round trip).
struct DecimalField: View {
    let title: String
    @Binding var value: Decimal?
    @State private var text = ""

    init(_ title: String, value: Binding<Decimal?>) {
        self.title = title
        _value = value
    }

    var body: some View {
        // A filled TextField hides its title, so label the row.
        LabeledContent(title) {
            TextField(title, text: $text)
                #if os(iOS)
                .keyboardType(.decimalPad)
                #endif
                .multilineTextAlignment(.trailing)
        }
        .onAppear {
            if let value { text = value.formatted(.number.grouping(.never)) }
        }
        .onChange(of: text) { _, newText in
            let trimmed = newText.trimmingCharacters(in: .whitespaces)
            value = trimmed.isEmpty ? nil : Decimal(string: trimmed, locale: .current)
        }
    }
}
