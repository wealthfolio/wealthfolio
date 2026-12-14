import SwiftUI
import WealthfolioBridge
import WealthfolioKit

struct SettingsView: View {
    @Environment(AppModel.self) private var app
    @State private var errorMessage: String?

    var body: some View {
        @Bindable var app = app
        Form {
            Section(L10n.t("native:general")) {
                CurrencyPicker(title: L10n.t("native:base_currency"), selection: setting(\.baseCurrency) {
                    SettingsPatch(baseCurrency: $0)
                })
                TimezonePicker(selection: setting(\.timezone) { SettingsPatch(timezone: $0) })
                Picker(selection: setting(\.formattingRegion) { SettingsPatch(formattingRegion: $0) }) {
                    ForEach(FormattingRegion.options, id: \.region) { option in
                        Text(verbatim: regionLabel(option)).tag(option.region)
                    }
                } label: {
                    // The Mac form right-aligns its labels; iOS starts them at the leading edge.
                    #if os(macOS)
                    let alignment = HorizontalAlignment.trailing
                    #else
                    let alignment = HorizontalAlignment.leading
                    #endif
                    VStack(alignment: alignment) {
                        Text(L10n.t("settings:formattingRegion.title"))
                        Text(verbatim: formatPreview).font(Theme.textXS).foregroundStyle(.secondary)
                    }
                }
                Picker(L10n.t("native:appearance"), selection: setting(\.theme) { SettingsPatch(theme: $0) }) {
                    Text(L10n.t("native:appearance_system")).tag("system")
                    Text(L10n.t("native:appearance_light")).tag("light")
                    Text(L10n.t("native:appearance_dark")).tag("dark")
                }
                Picker(L10n.t("native:returns"), selection: setting(\.defaultReturnMetric) {
                    SettingsPatch(defaultReturnMetric: $0)
                }) {
                    Text(L10n.t("native:time_weighted")).tag("twr")
                    Text(L10n.t("native:money_weighted")).tag("irr")
                }
                Toggle(isOn: $app.hidesAmounts) {
                    VStack(alignment: .leading) {
                        Text(L10n.t("native:privacy_mode"))
                        Text(L10n.t("native:privacy_mode_hint")).font(Theme.textXS).foregroundStyle(.secondary)
                    }
                }
            }
            if let errorMessage {
                Section { Text(errorMessage).foregroundStyle(Theme.destructive) }
            }
            Section {
                NavigationLink(L10n.t("native:accounts")) { AccountsView() }
                NavigationLink(L10n.t("native:market_data")) { MarketDataView() }
                if AddonHost.isBundled {
                    NavigationLink(L10n.t("settings:addons")) { AddonsView() }
                }
                NavigationLink(L10n.t("native:about")) { AboutView() }
            }
            Section(L10n.t("native:coming_next")) {
                Text(L10n.t("native:coming_next_items"))
                    .font(Theme.textCallout)
                    .foregroundStyle(.secondary)
            }
        }
        .signaturePage()
        .navigationTitle(L10n.t("settings:title"))
    }

    /// "Germany (de-DE)", as the web lists regions; "System" alone.
    private func regionLabel(_ option: (region: String, labelKey: String, locale: String?)) -> String {
        let name = L10n.t("settings:formattingRegion.options.\(option.labelKey)")
        return option.locale.map { "\(name) (\($0))" } ?? name
    }

    /// A sample amount and today's date in the chosen region's conventions;
    /// never masked, since it shows no data.
    private var formatPreview: String {
        let formatter = ValueFormatter(locale: app.formatter.locale)
        let sample = formatter.amount(Decimal(123_456_789) / 100, currency: app.baseCurrency)
        return "\(sample) · \(formatter.date(CalendarDay(date: Date()), style: .numeric))"
    }

    /// A binding that saves one setting through the core when changed.
    private func setting(
        _ keyPath: KeyPath<AppSettings, String>,
        patch: @escaping (String) -> SettingsPatch
    ) -> Binding<String> {
        Binding(
            get: { app.settings?[keyPath: keyPath] ?? "" },
            set: { newValue in
                Task {
                    do {
                        try await app.updateSettings(patch(newValue))
                        errorMessage = nil
                    } catch {
                        errorMessage = displayMessage(for: error)
                    }
                }
            }
        )
    }
}

struct MarketDataView: View {
    @Environment(AppModel.self) private var app
    @State private var model = MarketDataModel()

    var body: some View {
        LoadStateView(state: model.state, retry: reload) { providers in
            List(providers, id: \.id) { provider in
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text(verbatim: provider.name).font(Theme.textBase.weight(.semibold))
                        Spacer()
                        Text(L10n.t(provider.enabled ? "native:provider_enabled" : "native:provider_disabled"))
                            .font(Theme.textXS)
                            .foregroundStyle(provider.enabled ? Theme.success : Theme.mutedForeground)
                    }
                    HStack(spacing: 12) {
                        Text("\(L10n.t("native:provider_assets")): \(provider.assetCount)")
                        if provider.errorCount > 0 {
                            Text("\(L10n.t("native:provider_errors")): \(provider.errorCount)")
                                .foregroundStyle(Theme.warning)
                        }
                    }
                    .font(Theme.textXS)
                    .foregroundStyle(.secondary)
                    if let lastSync = provider.lastSyncedAt {
                        Text("\(L10n.t("native:provider_last_sync")): \(lastSync)")
                            .font(Theme.text2XS)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .signaturePage()
        .navigationTitle(L10n.t("native:market_data"))
        .task(id: app.dataVersion) {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }

    private func reload() {
        Task {
            guard let core = app.core else { return }
            await model.load(core: core)
        }
    }
}

struct AboutView: View {
    var body: some View {
        Form {
            LabeledContent(L10n.t("native:version"), value: bridgeVersion())
            Link("wealthfolio.app", destination: URL(string: "https://wealthfolio.app")!)
            Link("GitHub", destination: URL(string: "https://github.com/wealthfolio/wealthfolio")!)
        }
        .signaturePage()
        .navigationTitle(L10n.t("native:about"))
    }
}
