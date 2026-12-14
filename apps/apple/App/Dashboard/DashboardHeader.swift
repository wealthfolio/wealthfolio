import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// The top of a dashboard page: its name and period with arrows to the period
/// before and after, the page's figure with the privacy eye, and a line about
/// the period.
struct DashboardHeader<Figure: View, Detail: View>: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    let caption: String
    /// Above the figure when it belongs to now and the period does not.
    var note: String?
    let earlier: PeriodPick?
    let later: PeriodPick?
    let step: (PeriodPick) -> Void
    @ViewBuilder let figure: () -> Figure
    @ViewBuilder let detail: () -> Detail

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 4) {
                Eyebrow(caption)
                    .minimumScaleFactor(0.8)
                HStack(spacing: 0) {
                    arrow("ph-caret-left", L10n.t("spending:period.previousPeriod"), earlier)
                    arrow("ph-caret-right", L10n.t("spending:period.nextPeriod"), later)
                }
            }
            if let note {
                Text(verbatim: note)
                    .font(Theme.textXS)
                    .foregroundStyle(Theme.mutedForeground)
            }
            HStack(spacing: 6) {
                figure()
                InlinePrivacyToggle()
            }
            detail()
                .font(Theme.textSM.weight(.light))
                .frame(minHeight: 20)
        }
    }

    /// The web's button: 24, and 44 where a finger presses it.
    private var arrowSize: CGFloat {
        #if os(macOS)
        24
        #else
        sizeClass == .compact ? 44 : 32
        #endif
    }

    private func arrow(_ icon: String, _ label: String, _ pick: PeriodPick?) -> some View {
        Button {
            if let pick { step(pick) }
        } label: {
            PhIcon(icon, size: 11)
                .frame(width: arrowSize, height: arrowSize)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(pick == nil ? Theme.mutedForeground.opacity(0.5) : Theme.foreground)
        .disabled(pick == nil)
        .accessibilityLabel(label)
        .help(label)
    }
}

/// A page's main figure, its decimals quieter than the rest.
struct HeroAmount: View {
    @Environment(AppModel.self) private var app
    @Environment(\.horizontalSizeClass) private var sizeClass
    /// The web's hero figure: 32, and 30 on a phone.
    @ScaledMetric(relativeTo: .largeTitle) private var size: CGFloat = 32
    let value: Decimal?
    let currency: String
    /// "$1,124,244" without decimals, or "$1.1M".
    var style: Style = .full

    enum Style {
        case full, whole, compact
    }

    var body: some View {
        let formatter = app.formatter
        let amount = switch style {
        case .full: formatter.attributedAmount(value, currency: currency)
        case .whole: AttributedString?.none
        case .compact: formatter.attributedCompactAmount(value, currency: currency)
        }
        let plain = amount.map { String($0.characters) }
            ?? (style == .whole
                ? formatter.wholeAmount(value, currency: currency)
                : formatter.amount(value, currency: currency))
        text(plain, amount)
            .font(.system(size: min(sizeClass == .compact ? size * 30 / 32 : size, 52), weight: .regular))
            .tracking(-0.5)
            .monospacedDigit()
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .contentTransition(.numericText(value: value?.double ?? 0))
            .animation(.snappy, value: plain)
            .accessibilityLabel(app.hidesAmounts ? L10n.t("native:hidden_amount") : plain)
    }

    private func text(_ plain: String, _ amount: AttributedString?) -> Text {
        guard var amount else {
            return Text(verbatim: plain).foregroundStyle(Theme.foreground)
        }
        amount.foregroundColor = Theme.foreground
        for run in amount.runs where run.numberPart == .fraction || run.numberSymbol == .decimalSeparator {
            amount[run.range].foregroundColor = Theme.mutedForeground
        }
        return Text(amount)
    }
}

/// A grey bar where a figure is still loading.
struct FigurePlaceholder: View {
    var width: CGFloat = 120
    var height: CGFloat = 16

    var body: some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous)
            .fill(Theme.muted)
            .frame(width: width, height: height)
            .accessibilityLabel(L10n.t("native:loading"))
    }
}

/// A part of a page that could not load, in its own place.
struct PartError: View {
    let title: String
    let message: String?
    let retry: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            PhIcon("ph-warning-circle", size: 18)
                .foregroundStyle(Theme.destructive)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: title)
                    .font(Theme.textSM.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                if let message {
                    Text(verbatim: message)
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            Button(L10n.t("common:retry"), action: retry)
                .font(Theme.textXS.weight(.semibold))
                .buttonStyle(.bordered)
                .tint(Theme.foreground)
        }
        .dashboardCard()
    }
}

/// The chart of a page with its period chips and calendar button, over the
/// page's wash, then the page's cards.
struct DashboardBody<Chart: View, Periods: View, Content: View>: View {
    let color: Color
    let layout: DashboardLayout
    /// Between the period chips and the cards.
    var gap: CGFloat = 30
    @ViewBuilder let chart: () -> Chart
    @ViewBuilder let periods: () -> Periods
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(spacing: 0) {
            chart()
                .frame(maxWidth: .infinity)
                .frame(height: 280)
            periods()
                .frame(maxWidth: 560)
                .padding(.horizontal, layout.isRoomy ? 0 : 12)
                .padding(.top, 2)
            content()
                .padding(.horizontal, layout.contentInset)
                .padding(.top, gap)
                .padding(.bottom, 32)
        }
        .padding(.top, layout.isRoomy ? 8 : 24)
        .dashboardWash(color, minHeight: layout.washHeight)
    }
}

/// How a dashboard page arranges its cards in the room it has.
struct DashboardLayout: Equatable {
    var size: CGSize = .zero
    var headerHeight: CGFloat = 0

    /// The web's two columns start once its content area, inside its 40-point
    /// margins, fits 53rem.
    var isWide: Bool { size.width >= 848 + 80 }
    /// One column with the wide page's header and chips, as on an upright iPad.
    var isRoomy: Bool { size.width >= 600 }
    var headerInset: CGFloat { isWide ? 32 : isRoomy ? 24 : Theme.pageInset }
    var contentInset: CGFloat { isWide ? 40 : isRoomy ? 24 : Theme.pageInset }
    /// The wash runs from the chart to at least the foot of the page.
    var washHeight: CGFloat { size.height - headerHeight }
    /// The trailing column: a third, at least 24rem.
    var sideWidth: CGFloat { max(384, (size.width - 80 - 48) / 3) }
    /// The last of three equal columns, where the first two hold one card.
    var thirdWidth: CGFloat { (size.width - 80 - 48 * 2) / 3 }
    /// Under the window's toolbar, or under a phone's or tablet's.
    var headerTop: CGFloat {
        #if os(macOS)
        24
        #else
        isRoomy ? 16 : 12
        #endif
    }
}

/// A page's scroll view: measures the room, and stacks the header over the
/// body.
struct DashboardScroll<Header: View, Body: View>: View {
    @Environment(AppModel.self) private var app
    @State private var layout = DashboardLayout()
    @State private var isAtTop = true
    @ViewBuilder let header: (DashboardLayout) -> Header
    @ViewBuilder let content: (DashboardLayout) -> Body

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header(layout)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, layout.headerInset)
                    .padding(.top, layout.headerTop)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { layout.headerHeight = $0 }
                content(layout)
            }
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { layout.size = $0 }
        // The bar's blur reaches the caption: only once something is under it.
        .onScrollGeometryChange(for: Bool.self) {
            $0.contentOffset.y + $0.contentInsets.top <= 1
        } action: { _, top in
            isAtTop = top
        }
        .scrollEdgeEffectHidden(isAtTop, for: .top)
        #if os(macOS)
        // The window's toolbar has no background, and with none the system
        // draws no edge effect: the page fades out under it here.
        .overlay(alignment: .top) {
            Rectangle()
                .fill(Theme.pageTop)
                .mask(LinearGradient(
                    stops: [.init(color: .black, location: 0.6), .init(color: .clear, location: 1)],
                    startPoint: .top, endPoint: .bottom
                ))
                .frame(height: 72)
                .ignoresSafeArea(edges: .top)
                .opacity(isAtTop ? 0 : 1)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
        #endif
        .background(PageBackground())
        .refreshable { await app.refresh() }
    }
}

/// Two columns where there is room, one below the other where there is not.
struct DashboardColumns<Leading: View, Trailing: View>: View {
    let layout: DashboardLayout
    /// The trailing column's width, where it is not the usual one.
    var side: CGFloat?
    @ViewBuilder let leading: () -> Leading
    @ViewBuilder let trailing: () -> Trailing

    var body: some View {
        if layout.isWide {
            HStack(alignment: .top, spacing: 48) {
                VStack(spacing: 24) { leading() }
                    .frame(maxWidth: .infinity)
                VStack(spacing: 24) { trailing() }
                    .frame(width: side ?? layout.sideWidth)
            }
        } else {
            VStack(spacing: 28) {
                leading()
                trailing()
            }
        }
    }
}
