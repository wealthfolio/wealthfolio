import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// An amount that respects privacy mode.
struct AmountText: View {
    @Environment(AppModel.self) private var app
    let value: Decimal?
    let currency: String
    var signed = false

    var body: some View {
        let formatter = app.formatter
        let text = signed ? formatter.signedAmount(value, currency: currency) : formatter.amount(value, currency: currency)
        Text(text)
            .monospacedDigit()
            .contentTransition(.numericText())
            .accessibilityLabel(app.hidesAmounts ? L10n.t("native:hidden_amount") : text)
    }
}

/// A gain amount and/or percentage, colored by sign.
struct GainText: View {
    @Environment(AppModel.self) private var app
    let amount: Decimal?
    let percent: Decimal?
    let currency: String

    var body: some View {
        HStack(spacing: 4) {
            if amount != nil || percent == nil {
                Text(app.formatter.signedAmount(amount, currency: currency))
            }
            if let percent {
                Text(amount == nil ? app.formatter.percent(percent) : "(\(app.formatter.percent(percent)))")
            }
        }
        .monospacedDigit()
        .foregroundStyle(GainText.color(for: amount ?? percent))
    }

    static func color(for value: Decimal?) -> Color {
        guard let value, value != 0 else { return .secondary }
        return value > 0 ? .green : .red
    }
}

struct ErrorStateView: View {
    let message: String
    let retry: () -> Void

    var body: some View {
        ContentUnavailableView {
            Label(L10n.t("native:error_title"), systemImage: "exclamationmark.triangle")
        } description: {
            Text(message)
        } actions: {
            Button(L10n.t("native:retry"), action: retry)
                .buttonStyle(.borderedProminent)
        }
    }
}

/// Shows loading, error or content for a `LoadState`.
struct LoadStateView<Value, Content: View>: View {
    let state: LoadState<Value>
    let retry: () -> Void
    @ViewBuilder let content: (Value) -> Content

    var body: some View {
        switch state {
        case .idle, .loading:
            ProgressView(L10n.t("native:loading"))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            ErrorStateView(message: message, retry: retry)
        case .loaded(let value):
            content(value)
        }
    }
}

struct PeriodPicker: View {
    @Binding var period: ChartPeriod

    var body: some View {
        Picker(L10n.t("native:date"), selection: $period) {
            ForEach(Labels.periods, id: \.self) { period in
                Text(verbatim: Labels.period(period)).tag(period)
            }
        }
        .pickerStyle(.segmented)
    }
}

/// Toolbar toggle for privacy mode.
struct PrivacyToggle: View {
    @Environment(AppModel.self) private var app

    var body: some View {
        @Bindable var app = app
        Toggle(isOn: $app.hidesAmounts) {
            Label(L10n.t("native:privacy_mode"), systemImage: app.hidesAmounts ? "eye.slash" : "eye")
        }
        .toggleStyle(.button)
        .sensoryFeedback(.selection, trigger: app.hidesAmounts)
    }
}

/// Small activity row used by the activity list and account detail.
struct ActivityRow: View {
    let activity: ActivityRecord
    let timeZone: TimeZone

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(Labels.activityType(activity.activityType))
                    .font(.headline)
                Text(verbatim: [activity.assetSymbol.hasPrefix("$CASH") ? nil : activity.assetSymbol, activity.accountName]
                    .compactMap { $0 }
                    .filter { !$0.isEmpty }
                    .joined(separator: " · "))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                AmountText(value: displayAmount, currency: activity.currency)
                Text(CalendarDay(instant: activity.date, in: timeZone)?.formatted() ?? "")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    /// Trades show quantity × price as the core stored them; others their amount.
    private var displayAmount: Decimal? {
        if let amount = activity.amount { return amount }
        if let quantity = activity.quantity, let price = activity.unitPrice { return quantity * price }
        return nil
    }
}

extension AppModel {
    /// The settings timezone, used to show activity days as the web app does.
    var timeZone: TimeZone {
        settings.flatMap { TimeZone(identifier: $0.timezone) } ?? .current
    }
}
