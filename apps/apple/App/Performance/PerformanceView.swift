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
            ScrollView {
                VStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 12) {
                        Picker(L10n.t("native:scope"), selection: $model.accountId) {
                            Text(L10n.t("native:portfolio")).tag(String?.none)
                            ForEach(model.accounts, id: \.id) { account in
                                Text(account.name).tag(Optional(account.id))
                            }
                        }
                        .pickerStyle(.menu)
                        .buttonStyle(.glass)
                        .padding(.horizontal, Theme.pageInset)

                        if let presented = report.presentedReturn {
                            VStack(alignment: .leading, spacing: 6) {
                                Eyebrow("\(Labels.returnMethod(presented.method)) · \(Labels.period(model.period))")
                                GainText(amount: nil, percent: presented.value, currency: report.currency)
                                    .font(.system(size: 36, weight: .regular))
                                    .tracking(-0.5)
                                if let reason = presented.chosenUnavailableReason, presented.isFallback {
                                    Text(reason).font(.caption).foregroundStyle(Theme.mutedForeground)
                                }
                            }
                            .padding(.horizontal, Theme.pageInset)
                        }
                        ValueChart(
                            points: report.presentedSeries.chartPoints,
                            format: { app.formatter.percent($0) },
                            showsAxis: true
                        )
                        .frame(height: 220)
                        .padding(.horizontal, Theme.pageInset)
                        PeriodPicker(period: $model.period)
                            .padding(.horizontal, 8)
                    }
                    .padding(.vertical, 16)
                    .card(padding: 0)

                    VStack(alignment: .leading, spacing: 0) {
                        Eyebrow(L10n.t("native:returns"))
                            .padding(.horizontal, Theme.pageInset)
                            .padding(.top, 16)
                            .padding(.bottom, 4)
                        returnRow(.timeWeighted, report.timeWeighted)
                        hairline
                        returnRow(.moneyWeighted, report.moneyWeighted)
                        hairline
                        returnRow(.returnOnCost, report.returnOnCost)
                    }
                    .card(padding: 0)

                    VStack(alignment: .leading, spacing: 0) {
                        row(L10n.t("native:gain")) {
                            GainText(amount: report.gain, percent: nil, currency: report.currency)
                        }
                        if let startValue = report.startValue {
                            hairline
                            row(L10n.t("native:market_value")) {
                                HStack(spacing: 6) {
                                    AmountText(value: startValue, currency: report.currency)
                                    Image(systemName: "arrow.forward")
                                        .font(.caption)
                                        .foregroundStyle(Theme.mutedForeground)
                                    AmountText(value: report.endValue, currency: report.currency)
                                }
                                .lineLimit(1)
                                .minimumScaleFactor(0.7)
                            }
                        }
                    }
                    .card(padding: 0)

                    if !report.warnings.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            ForEach(report.warnings, id: \.self) { warning in
                                Label(warning, systemImage: "info.circle")
                                    .font(.caption)
                                    .foregroundStyle(Theme.mutedForeground)
                            }
                        }
                        .card()
                    }
                }
                .padding(.horizontal, Theme.pageInset)
                .padding(.bottom, 24)
            }
        }
        .background(PageBackground())
        .navigationTitle(L10n.t("native:performance"))
        .refreshable { await app.refresh() }
        .task(id: TaskKey(version: app.dataVersion, period: model.period, accountId: model.accountId)) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private var hairline: some View {
        Rectangle().fill(Theme.border).frame(height: 0.5).padding(.leading, Theme.pageInset)
    }

    private func row(_ title: String, @ViewBuilder value: () -> some View) -> some View {
        HStack {
            Text(verbatim: title).foregroundStyle(Theme.mutedForeground)
            Spacer(minLength: 12)
            value().font(.body.weight(.medium))
        }
        .padding(.horizontal, Theme.pageInset)
        .padding(.vertical, 13)
    }

    private struct TaskKey: Equatable {
        let version: Int
        let period: ChartPeriod
        let accountId: String?
    }

    private func returnRow(_ method: ReturnMethod, _ view: ReturnView) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(Labels.returnMethod(method)).foregroundStyle(Theme.foreground)
            Spacer(minLength: 12)
            VStack(alignment: .trailing, spacing: 2) {
                if let period = view.period {
                    GainText(amount: nil, percent: period, currency: "")
                        .font(.body.weight(.semibold))
                } else {
                    Text(view.unavailableReason ?? "–")
                        .font(.caption)
                        .foregroundStyle(Theme.mutedForeground)
                        .multilineTextAlignment(.trailing)
                }
                if let annualized = view.annualized, model.state.value?.presentedReturn?.annualized != nil {
                    Text("\(L10n.t("native:annualized")) \(app.formatter.percent(annualized))")
                        .font(.caption)
                        .monospacedDigit()
                        .foregroundStyle(Theme.mutedForeground)
                }
            }
        }
        .padding(.horizontal, Theme.pageInset)
        .padding(.vertical, 13)
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}
