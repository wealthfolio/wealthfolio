import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The period's return. It opens what the figure means: both methods, the
/// amounts behind them, and the choice of method (`return-percent.tsx`).
struct ReturnButton: View {
    @Environment(AppModel.self) private var app
    let report: PerformanceReport?
    let presented: PresentedReturn?
    let accounts: [AccountRecord]
    @State private var isOpen = false

    var body: some View {
        Button {
            isOpen = true
        } label: {
            HStack(spacing: 6) {
                if let presented {
                    GainText(amount: nil, percent: presented.value, currency: app.baseCurrency, rollsPercent: true)
                        .underline(pattern: .dot, color: Theme.mutedForeground.opacity(0.5))
                    if presented.isFallback {
                        Text(Labels.returnShortName(presented.method))
                            .font(Theme.textXS)
                            .foregroundStyle(Theme.mutedForeground)
                    }
                } else {
                    Text(L10n.t("performance:not_available"))
                        .underline(pattern: .dot, color: Theme.mutedForeground.opacity(0.5))
                        .foregroundStyle(Theme.mutedForeground)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t(
            "performance:return_view.trigger_label",
            Labels.returnName(presented?.method ?? app.returnMethod),
            presented.map { app.formatter.percent($0.value) } ?? L10n.t("performance:not_available")
        ))
        .popover(isPresented: $isOpen) {
            ScrollView {
                ReturnDetails(report: report, presented: presented, accounts: accounts)
                    .padding(20)
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(minWidth: 320, idealWidth: 340)
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationBackground(Theme.card)
        }
    }
}

extension AppModel {
    /// The method chosen in Settings, as the core reads the saved value.
    var returnMethod: ReturnMethod {
        settings?.defaultReturnMetric == "twr" ? .timeWeighted : .moneyWeighted
    }
}

private struct ReturnDetails: View {
    @Environment(AppModel.self) private var app
    let report: PerformanceReport?
    let presented: PresentedReturn?
    let accounts: [AccountRecord]
    @State private var saveError: String?

    private static let shownTransfers = 3

    var body: some View {
        let chosen = app.returnMethod
        let shown = presented?.method ?? chosen
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text(Labels.returnName(shown))
                    .font(Theme.textBase.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                Text(Labels.returnExplainer(shown))
                    .foregroundStyle(Theme.mutedForeground)
            }
            if presented?.isFallback ?? true {
                Text(verbatim: [
                    L10n.t("performance:return_view.chosen_unavailable", Labels.returnName(chosen)),
                    Labels.returnReason(view(chosen)?.unavailableReasonCode),
                ].compactMap { $0 }.joined(separator: " "))
                .foregroundStyle(Theme.mutedForeground)
            }
            if let transfers = report?.unclassifiedTransfers, !transfers.isEmpty {
                unclassified(transfers)
            }
            VStack(spacing: 6) {
                methodRow(.timeWeighted)
                methodRow(.moneyWeighted)
                if report?.returnOnCost.period != nil { methodRow(.returnOnCost) }
            }
            if let report { amounts(report) }
            Picker(L10n.t("performance:return_view.method_label"), selection: methodChoice) {
                Text(Labels.returnName(.timeWeighted)).tag(ReturnMethod.timeWeighted)
                Text(Labels.returnName(.moneyWeighted)).tag(ReturnMethod.moneyWeighted)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            if let saveError {
                Text(verbatim: saveError).font(Theme.textXS).foregroundStyle(Theme.destructive)
            }
        }
        .font(Theme.textSM)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var methodChoice: Binding<ReturnMethod> {
        Binding { app.returnMethod } set: { method in
            Task {
                do {
                    try await app.updateSettings(
                        SettingsPatch(defaultReturnMetric: method == .timeWeighted ? "twr" : "irr")
                    )
                    saveError = nil
                    app.noteLocalChange()
                } catch {
                    saveError = displayMessage(for: error)
                }
            }
        }
    }

    private func view(_ method: ReturnMethod) -> ReturnView? {
        switch method {
        case .timeWeighted: report?.timeWeighted
        case .moneyWeighted: report?.moneyWeighted
        case .returnOnCost: report?.returnOnCost
        }
    }

    private func methodRow(_ method: ReturnMethod) -> some View {
        let values = view(method)
        return HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(Labels.returnName(method))
                .foregroundStyle(Theme.foreground)
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 2) {
                if let value = values?.period {
                    GainText(amount: nil, percent: value, currency: app.baseCurrency)
                    if let yearly = values?.annualized {
                        Text(L10n.t("performance:return_view.yearly_rate", app.formatter.percent(yearly)))
                            .font(Theme.textXS)
                            .foregroundStyle(Theme.mutedForeground)
                    }
                } else {
                    Text(L10n.t("performance:not_available"))
                        .foregroundStyle(Theme.mutedForeground)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func unclassified(_ transfers: [PerformanceUnclassifiedTransfer]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(L10n.t("performance:return_view.unclassified_transfers.intro"))
                .foregroundStyle(Theme.mutedForeground)
            ForEach(transfers.prefix(Self.shownTransfers), id: \.activityId) { transfer in
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(app.formatter.date(CalendarDay(transfer.date)))
                            .foregroundStyle(Theme.foreground)
                        if let account = accounts.first(where: { $0.id == transfer.accountId }) {
                            Text(verbatim: account.name)
                                .font(Theme.textXS)
                                .foregroundStyle(Theme.mutedForeground)
                        }
                    }
                    Spacer(minLength: 12)
                    if let amount = transfer.amount {
                        AmountText(value: transfer.outflow ? -amount : amount, currency: transfer.currency)
                            .foregroundStyle(Theme.foreground)
                    }
                }
            }
            if transfers.count > Self.shownTransfers {
                Text(L10n.plural("account:more_count", count: transfers.count - Self.shownTransfers))
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    @ViewBuilder private func amounts(_ report: PerformanceReport) -> some View {
        let start = (report.amountsStartDate ?? report.startDate).flatMap { CalendarDay($0) }
        let end = report.endDate.flatMap { CalendarDay($0) }
        VStack(alignment: .leading, spacing: 5) {
            Hairline().padding(.bottom, 6)
            if let start, let end {
                Text(L10n.t("account:from_to", app.formatter.date(start), app.formatter.date(end)))
                    .foregroundStyle(Theme.mutedForeground)
            }
            amountRow("start_value", report.startValue, report)
            amountRow("money_in", report.moneyIn, report, isFlow: true)
            amountRow("money_out", report.moneyOut, report, isFlow: true)
            amountRow("capital", report.capital, report)
            if let gain = report.amountsGain {
                labelled("gain") { GainText(amount: gain, percent: nil, currency: report.currency) }
            }
            amountRow("end_value", report.endValue, report)
            if report.flows == .inferred, report.moneyIn != nil || report.moneyOut != nil {
                Text(L10n.t("performance:return_view.amounts.estimated"))
                    .foregroundStyle(Theme.mutedForeground)
            }
            if !report.parts.isEmpty { parts(report) }
        }
        .font(Theme.textXS)
    }

    @ViewBuilder private func amountRow(
        _ key: String,
        _ value: Decimal?,
        _ report: PerformanceReport,
        isFlow: Bool = false
    ) -> some View {
        if let value {
            labelled(key) {
                AmountText(value: value, currency: report.currency).foregroundStyle(Theme.foreground)
            }
        } else if isFlow, report.flows == .missing {
            labelled(key) {
                Text(L10n.t("performance:return_view.amounts.unknown")).foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    private func labelled(_ key: String, @ViewBuilder value: () -> some View) -> some View {
        HStack {
            Text(L10n.t("performance:return_view.amounts.\(key)"))
                .foregroundStyle(Theme.mutedForeground)
            Spacer(minLength: 12)
            value()
        }
        .accessibilityElement(children: .combine)
    }

    private func parts(_ report: PerformanceReport) -> some View {
        Grid(alignment: .trailing, horizontalSpacing: 12, verticalSpacing: 4) {
            GridRow {
                Text(L10n.t("performance:return_view.amounts.by_tracking")).gridColumnAlignment(.leading)
                Spacer(minLength: 0)
                Text(L10n.t("performance:return_view.amounts.gain"))
                Text(L10n.t("performance:return_view.amounts.capital"))
            }
            .foregroundStyle(Theme.mutedForeground)
            ForEach(Array(report.parts.enumerated()), id: \.offset) { _, part in
                GridRow {
                    Text(L10n.t(
                        part.tracking == .holdings
                            ? "performance:return_view.amounts.part_holdings"
                            : "performance:return_view.amounts.part_transactions"
                    ))
                    Spacer(minLength: 0)
                    GainText(amount: part.gain, percent: nil, currency: report.currency)
                    AmountText(value: part.capital, currency: report.currency)
                }
            }
        }
        .padding(.top, 8)
    }
}
