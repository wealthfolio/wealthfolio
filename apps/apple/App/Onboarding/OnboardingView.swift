import SwiftUI
import WealthfolioKit

/// First run: base currency and timezone, the two values the web onboarding
/// requires before the app opens. Defaults come from the device.
struct OnboardingView: View {
    @Environment(AppModel.self) private var app
    @State private var currency = Locale.current.currency?.identifier ?? "USD"
    @State private var timezone = TimeZone.current.identifier
    @State private var isSaving = false
    @State private var errorMessage: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    VStack(alignment: .leading, spacing: 10) {
                        Text(L10n.t("native:welcome_title"))
                            .font(.largeTitle.weight(.bold))
                            .tracking(-0.8)
                            .foregroundStyle(Theme.foreground)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(L10n.t("native:welcome_message"))
                            .foregroundStyle(Theme.mutedForeground)
                    }
                    .padding(.top, 24)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 0, leading: 4, bottom: 8, trailing: 4))
                }
                Section {
                    CurrencyPicker(title: L10n.t("native:base_currency"), selection: $currency)
                    TimezonePicker(selection: $timezone)
                }
                if let errorMessage {
                    Section { Text(errorMessage).foregroundStyle(Theme.destructive) }
                }
            }
            .signaturePage()
            .safeAreaInset(edge: .bottom) {
                Button {
                    Task { await save() }
                } label: {
                    Text(L10n.t("native:get_started"))
                        .fontWeight(.semibold)
                        .foregroundStyle(Theme.primaryForeground)
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.glassProminent)
                .controlSize(.large)
                .disabled(isSaving)
                .padding()
            }
        }
    }

    private func save() async {
        isSaving = true
        defer { isSaving = false }
        do {
            try await app.completeOnboarding(baseCurrency: currency, timezone: timezone)
        } catch {
            errorMessage = displayMessage(for: error)
        }
    }
}

struct CurrencyPicker: View {
    let title: String
    @Binding var selection: String

    private var codes: [String] {
        Array(Set(Locale.commonISOCurrencyCodes + [selection])).sorted()
    }

    var body: some View {
        Picker(title, selection: $selection) {
            ForEach(codes, id: \.self) { code in
                Text(verbatim: label(for: code)).tag(code)
            }
        }
    }

    private func label(for code: String) -> String {
        let name = Locale.current.localizedString(forCurrencyCode: code)
        return name.map { "\(code) – \($0)" } ?? code
    }
}

struct TimezonePicker: View {
    @Binding var selection: String

    var body: some View {
        NavigationLink {
            TimezoneList(selection: $selection)
        } label: {
            LabeledContent(L10n.t("native:timezone"), value: selection)
        }
    }
}

private struct TimezoneList: View {
    @Binding var selection: String
    @State private var query = ""
    @Environment(\.dismiss) private var dismiss

    private var identifiers: [String] {
        let all = TimeZone.knownTimeZoneIdentifiers
        guard !query.isEmpty else { return all }
        return all.filter { $0.localizedCaseInsensitiveContains(query) }
    }

    var body: some View {
        List(identifiers, id: \.self) { identifier in
            Button {
                selection = identifier
                dismiss()
            } label: {
                HStack {
                    Text(verbatim: identifier).foregroundStyle(.primary)
                    Spacer()
                    if identifier == selection {
                        Image(systemName: "checkmark").foregroundStyle(.tint)
                    }
                }
            }
        }
        .searchable(text: $query)
        .signaturePage()
        .navigationTitle(L10n.t("native:timezone"))
    }
}
