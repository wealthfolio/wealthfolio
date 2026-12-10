import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Cumulative return chart and returns for a period, for the portfolio or one account.
struct PerformanceView: View {
    @Environment(AppModel.self) private var app
    @State private var model = PerformanceModel()

    var body: some View {
        @Bindable var model = model
        LoadStateView(state: model.state, retry: reload) { report in
            List {
                Section {
                    Picker(L10n.t("native:scope"), selection: $model.accountId) {
                        Text(L10n.t("native:portfolio")).tag(String?.none)
                        ForEach(model.accounts, id: \.id) { account in
                            Text(account.name).tag(Optional(account.id))
                        }
                    }
                    PeriodPicker(period: $model.period)
                    if let presented = report.presentedReturn {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(Labels.returnMethod(presented.method))
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                            GainText(amount: nil, percent: presented.value, currency: report.currency)
                                .font(.largeTitle.bold())
                            if let reason = presented.chosenUnavailableReason, presented.isFallback {
                                Text(reason).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                    ValueChart(
                        points: report.presentedSeries.chartPoints,
                        format: { app.formatter.percent($0) }
                    )
                }
                .listRowSeparator(.hidden)

                Section(L10n.t("native:returns")) {
                    returnRow(.timeWeighted, report.timeWeighted)
                    returnRow(.moneyWeighted, report.moneyWeighted)
                    returnRow(.returnOnCost, report.returnOnCost)
                }

                Section {
                    LabeledContent(L10n.t("native:gain")) {
                        GainText(amount: report.gain, percent: nil, currency: report.currency)
                    }
                    if let startValue = report.startValue {
                        LabeledContent(L10n.t("native:market_value")) {
                            HStack {
                                AmountText(value: startValue, currency: report.currency)
                                Image(systemName: "arrow.forward").flipsForRightToLeftLayoutDirection(true)
                                AmountText(value: report.endValue, currency: report.currency)
                            }
                        }
                    }
                }

                if !report.warnings.isEmpty {
                    Section {
                        ForEach(report.warnings, id: \.self) { warning in
                            Label(warning, systemImage: "info.circle").font(.caption)
                        }
                    }
                }
            }
        }
        .navigationTitle(L10n.t("native:performance"))
        .refreshable { await app.refresh() }
        .task(id: TaskKey(version: app.dataVersion, period: model.period, accountId: model.accountId)) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: ChartPeriod
        let accountId: String?
    }

    private func returnRow(_ method: ReturnMethod, _ view: ReturnView) -> some View {
        LabeledContent(Labels.returnMethod(method)) {
            VStack(alignment: .trailing) {
                if let period = view.period {
                    GainText(amount: nil, percent: period, currency: "")
                } else {
                    Text(view.unavailableReason ?? "–").font(.caption).foregroundStyle(.secondary)
                }
                if let annualized = view.annualized, model.state.value?.presentedReturn?.annualized != nil {
                    Text("\(L10n.t("native:annualized")) \(app.formatter.percent(annualized))")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}
