import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// An amount that respects privacy mode. It changes in place, as the web's
/// `AmountDisplay` does; gains are the numbers that roll (`GainText`).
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
            .accessibilityLabel(app.hidesAmounts ? L10n.t("native:hidden_amount") : text)
    }
}

/// A gain amount and/or percentage, colored by sign. Both together are
/// split by a hairline, as on the web. The amount rolls to a new value, as
/// the web's `GainAmount` does.
struct GainText: View {
    @Environment(AppModel.self) private var app
    let amount: Decimal?
    let percent: Decimal?
    let currency: String
    /// Off where the total beside it already names the currency.
    var showsCurrency = true
    /// On where the web passes `animated` to `GainPercent`: headline figures, not rows.
    var rollsPercent = false

    var body: some View {
        let color = GainText.color(for: amount ?? percent)
        HStack(spacing: 8) {
            if amount != nil || percent == nil {
                RollingNumber(
                    text: showsCurrency
                        ? app.formatter.signedAmount(amount, currency: currency) : app.formatter.signedNumber(amount),
                    value: amount,
                    color: color
                )
            }
            if amount != nil, percent != nil {
                Rectangle()
                    .fill(Theme.secondary)
                    .frame(width: 1)
                    .frame(maxHeight: .infinity)
            }
            if let percent {
                if rollsPercent {
                    RollingNumber(text: app.formatter.percent(percent), value: percent, color: color)
                } else {
                    Text(app.formatter.percent(percent))
                }
            }
        }
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .monospacedDigit()
        .foregroundStyle(color)
    }

    static func color(for value: Decimal?) -> Color {
        guard let value, value != 0 else { return Theme.mutedForeground }
        return value > 0 ? Theme.gain : Theme.loss
    }
}

/// A gain percentage on a pill tinted with its colour, as the web's badge
/// variant.
struct GainBadge: View {
    @Environment(AppModel.self) private var app
    let percent: Decimal?

    var body: some View {
        let color = GainText.color(for: percent)
        Text(app.formatter.percent(percent))
            .monospacedDigit()
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .frame(minWidth: 60)
            .background(Capsule().fill(color.opacity(0.12)))
    }
}

struct ErrorStateView: View {
    let message: String
    let retry: () -> Void

    var body: some View {
        ContentUnavailableView {
            EmptyStateLabel(L10n.t("native:error_title"), icon: "ph-warning")
        } description: {
            Text(message)
        } actions: {
            Button(L10n.t("native:retry"), action: retry)
                .buttonStyle(.glassProminent)
                .foregroundStyle(Theme.primaryForeground)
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
        ChipPicker(
            options: Labels.periods.map { (value: $0, label: Labels.period($0)) },
            selection: $period
        )
        .accessibilityLabel(L10n.t("native:date"))
    }
}

/// Toolbar toggle for privacy mode.
struct PrivacyToggle: View {
    @Environment(AppModel.self) private var app

    var body: some View {
        @Bindable var app = app
        Toggle(isOn: $app.hidesAmounts) {
            Label(L10n.t("native:privacy_mode"), ph: app.hidesAmounts ? "ph-eye-slash" : "ph-eye", size: 20)
        }
        .toggleStyle(.button)
        .sensoryFeedback(.selection, trigger: app.hidesAmounts)
    }
}

/// The eye beside a hero figure, as on the web dashboard.
struct InlinePrivacyToggle: View {
    @Environment(AppModel.self) private var app

    var body: some View {
        Button {
            app.hidesAmounts.toggle()
        } label: {
            PhIcon(app.hidesAmounts ? "ph-eye" : "ph-eye-slash", size: 22)
                .foregroundStyle(Theme.mutedForeground)
                .frame(width: 32, height: 32)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t("native:privacy_mode"))
        .accessibilityAddTraits(app.hidesAmounts ? .isSelected : [])
        .sensoryFeedback(.selection, trigger: app.hidesAmounts)
    }
}

/// Small activity row used by the activity list and account detail.
struct ActivityRow: View {
    @Environment(AppModel.self) private var app
    let activity: ActivityRecord
    let timeZone: TimeZone

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            TickerAvatar(
                symbol: activity.assetSymbol.hasPrefix("$CASH") ? nil : activity.assetSymbol,
                instrumentType: activity.instrumentType,
                size: 36
            ) {
                PhIcon(Self.icon(for: activity.activityType), size: 18)
                    .foregroundStyle(Theme.foreground)
                    .frame(width: 36, height: 36)
                    .background(Theme.secondary, in: Circle())
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(Labels.activityType(activity.activityType))
                    .font(Theme.textBase.weight(.semibold))
                Text(verbatim: [activity.assetSymbol.hasPrefix("$CASH") ? nil : activity.assetSymbol, activity.accountName]
                    .compactMap { $0 }
                    .filter { !$0.isEmpty }
                    .joined(separator: " · "))
                    .font(Theme.textSM)
                    .foregroundStyle(Theme.mutedForeground)
                    .lineLimit(1)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                AmountText(value: displayAmount, currency: activity.currency)
                    .font(Theme.textBase.weight(.semibold))
                Text(app.formatter.date(CalendarDay(instant: activity.date, in: timeZone)))
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
    }

    /// An icon per activity type; the label beside it says the type.
    static func icon(for type: String) -> String {
        switch type.uppercased() {
        case "BUY": "ph-plus"
        case "SELL": "ph-minus"
        case "DIVIDEND": "ph-currency-dollar"
        case "INTEREST": "ph-percent"
        case "DEPOSIT", "TRANSFER_IN": "ph-arrow-down"
        case "WITHDRAWAL", "TRANSFER_OUT": "ph-arrow-up"
        case "FEE": "ph-receipt"
        case "TAX": "ph-bank"
        case "SPLIT": "ph-arrows-split"
        default: "ph-circle"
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
