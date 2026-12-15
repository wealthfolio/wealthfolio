#if DEBUG
import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Every shared component in any theme, mode, font and gain colours, to
/// review the design system in one place. Debug builds only. What is picked
/// here is tried on, never saved: leaving the screen puts the profile's own
/// back.
struct DesignGalleryView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.colorScheme) private var systemScheme
    @State private var themeId = ThemeStore.shared.tokens.id
    @State private var mode = Mode.system
    @State private var font = ThemeStore.shared.font
    @State private var gainColors = ThemeStore.shared.gainColors
    @State private var chip = "b"
    @State private var period = ChartPeriod.threeMonths

    private enum Mode: String, CaseIterable {
        case system = "System", light = "Light", dark = "Dark"

        var scheme: ColorScheme? {
            switch self {
            case .system: nil
            case .light: .light
            case .dark: .dark
            }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                pickers
                colors
                type
                cards
                values
                controls
                states
            }
            .padding(Theme.pageInset)
        }
        .background(PageBackground())
        // The mode is tried on inside the screen only: the app's own comes
        // from the profile's setting, and the bars keep it.
        .environment(\.colorScheme, mode.scheme ?? systemScheme)
        .navigationTitle(Text(verbatim: "Design system"))
        .onChange(of: [themeId, font.rawValue, gainColors.rawValue]) {
            ThemeStore.shared.apply(themeId: themeId, gainColors: gainColors.rawValue, font: font.rawValue)
        }
        .onDisappear {
            ThemeStore.shared.apply(
                themeId: app.settings?.themeId,
                gainColors: app.settings?.gainColors,
                font: app.settings?.font
            )
        }
    }

    private var pickers: some View {
        VStack(alignment: .leading, spacing: 8) {
            ChipPicker(options: ThemeTokens.all.map { (value: $0.id, label: $0.name) }, selection: $themeId)
            ChipPicker(options: Mode.allCases.map { (value: $0, label: $0.rawValue) }, selection: $mode)
            ChipPicker(
                options: [(value: ThemeFont.sans, label: "Sans"), (.serif, "Serif"), (.mono, "Mono")],
                selection: $font
            )
            ChipPicker(
                options: [(value: GainColors.greenUp, label: "Green up"), (.redUp, "Red up"), (.redUpBlueDown, "Red up, blue down")],
                selection: $gainColors
            )
        }
        .padding(8)
        .card(padding: 0)
    }

    private var colors: some View {
        let roles: [(String, Color)] = [
            ("pageTop", Theme.pageTop), ("pageBottom", Theme.pageBottom), ("card", Theme.card),
            ("popover", Theme.popover), ("foreground", Theme.foreground),
            ("mutedForeground", Theme.mutedForeground), ("border", Theme.border),
            ("secondary", Theme.secondary), ("muted", Theme.muted), ("accent", Theme.accent),
            ("primary", Theme.primary), ("primaryForeground", Theme.primaryForeground),
            ("success", Theme.success), ("destructive", Theme.destructive), ("warning", Theme.warning),
            ("info", Theme.info), ("gain", Theme.gain), ("loss", Theme.loss),
            ("investments", Theme.investments), ("netWorth", Theme.netWorth), ("spending", Theme.spending),
            ("saving", Theme.saving), ("thumb", Theme.thumb), ("chartStone", Theme.chartStone),
        ]
        return section("Colours") {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 104), spacing: 8, alignment: .leading)], alignment: .leading, spacing: 8) {
                ForEach(roles, id: \.0) { role in
                    HStack(spacing: 6) {
                        swatch(role.1)
                        Text(verbatim: role.0).font(Theme.text2XS).foregroundStyle(Theme.mutedForeground).lineLimit(1)
                    }
                }
            }
            Hairline()
            HStack(spacing: 4) {
                ForEach(Theme.chart.indices, id: \.self) { index in
                    RoundedRectangle(cornerRadius: 4, style: .continuous).fill(Theme.chart[index]).frame(height: 24)
                }
            }
            HStack(spacing: 4) {
                ForEach(Theme.spendingBar.indices, id: \.self) { index in
                    RoundedRectangle(cornerRadius: 4, style: .continuous).fill(Theme.spendingBar[index]).frame(height: 12)
                }
            }
        }
    }

    private func swatch(_ color: Color) -> some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous)
            .fill(color)
            .frame(width: 24, height: 24)
            .overlay { RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(Theme.border) }
    }

    private var type: some View {
        let steps: [(String, Font)] = [
            ("textDisplay", Theme.textDisplay), ("text2XL", Theme.text2XL), ("textXL", Theme.textXL),
            ("textBase", Theme.textBase), ("textCallout", Theme.textCallout), ("textSM", Theme.textSM),
            ("textNote", Theme.textNote), ("textXS", Theme.textXS), ("text2XS", Theme.text2XS),
        ]
        return section("Type") {
            ForEach(steps, id: \.0) { step in
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: "Brokerage 1,234.56").font(step.1).foregroundStyle(Theme.foreground).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(verbatim: step.0).font(Theme.text2XS).foregroundStyle(Theme.mutedForeground)
                }
            }
        }
    }

    private var cards: some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle("Section title")
            VStack(alignment: .leading, spacing: 12) {
                CardTitle("Card title") {
                    ChipPicker(options: [(value: "a", label: "1M"), ("b", "3M"), ("c", "1Y")], selection: $chip, fit: .small)
                }
                Eyebrow("Eyebrow · 3M")
                row("category-Briefcase", "A row", "First line of detail")
                Hairline()
                row("ph-group", "A row with a long name that wraps", "Second line of detail")
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: "A panel set into the card").font(Theme.textSM.weight(.medium))
                        .padding(12)
                    Hairline().padding(.horizontal, 12)
                    Text(verbatim: "With a line between its rows").font(Theme.textSM.weight(.medium))
                        .padding(12)
                }
                .foregroundStyle(Theme.foreground)
                .frame(maxWidth: .infinity, alignment: .leading)
                .cardWell(margin: 6)
            }
            .dashboardCard()
            HStack(spacing: 12) {
                IconTile("category-CreditCard")
                Text(verbatim: "A card of one row").font(Theme.textBase.weight(.semibold)).foregroundStyle(Theme.foreground)
            }
            .card()
        }
    }

    private func row(_ icon: String, _ title: String, _ detail: String) -> some View {
        HStack(spacing: 12) {
            IconTile(icon)
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: title).font(Theme.textBase.weight(.semibold)).foregroundStyle(Theme.foreground)
                Text(verbatim: detail).font(Theme.textNote).foregroundStyle(Theme.mutedForeground)
            }
            Spacer(minLength: 10)
            VStack(alignment: .trailing, spacing: 3) {
                AmountText(value: 12_345.67, currency: "USD").font(Theme.textBase.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                GainText(amount: 123.45, percent: 0.0123, currency: "USD", showsCurrency: false)
                    .font(Theme.textNote.weight(.medium))
            }
        }
    }

    private var values: some View {
        section("Values") {
            HStack {
                AmountText(value: 1_234_567.89, currency: "USD").font(Theme.text2XL).foregroundStyle(Theme.foreground)
                Spacer()
                InlinePrivacyToggle()
            }
            GainText(amount: 4_321.5, percent: 0.0432, currency: "USD").font(Theme.textSM)
            GainText(amount: -987.65, percent: -0.021, currency: "USD").font(Theme.textSM)
            GainText(amount: 0, percent: 0, currency: "USD").font(Theme.textSM)
            HStack(spacing: 8) {
                GainBadge(percent: 0.3073)
                GainBadge(percent: -0.0545)
                GainBadge(percent: 0)
                CategoryBadge(name: "Groceries", color: Theme.chart1, icon: "Utensils")
                CategoryBadge(name: "No colour", color: nil, icon: nil)
            }
            .font(Theme.textXS)
        }
    }

    private var controls: some View {
        section("Controls") {
            PeriodPicker(period: $period)
            ChipPicker(options: [(value: "a", label: "Value"), ("b", "Return"), ("c", "Income")], selection: $chip, fit: .phone)
            HStack(spacing: 12) {
                Button { } label: { Text(verbatim: "Prominent") }.buttonStyle(.glassProminent)
                    .foregroundStyle(Theme.primaryForeground)
                Button { } label: { Text(verbatim: "Glass") }.buttonStyle(.glass)
                Button { } label: { Text(verbatim: "Plain") }
                Toggle(isOn: .constant(true)) { EmptyView() }.labelsHidden()
            }
            HStack {
                CardLinkText("View all", showsCaret: true)
                Spacer()
                ListSectionTitle("List section")
            }
        }
    }

    private var states: some View {
        section("States") {
            ProgressView(L10n.t("native:loading")).frame(maxWidth: .infinity)
            Hairline()
            ContentUnavailableView {
                EmptyStateLabel("Nothing here yet", icon: "ph-wallet")
            } description: {
                Text(verbatim: "An empty state says what will show up.")
            }
            Hairline()
            ErrorStateView(message: "A failed load says what went wrong.") {}
        }
    }

    private func section(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            CardTitle(title)
            content()
        }
        .dashboardCard()
    }
}
#endif
