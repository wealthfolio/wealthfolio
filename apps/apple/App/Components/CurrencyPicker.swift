import SwiftUI
import WealthfolioKit

/// A form row that opens the currency list, as the timezone row does.
struct CurrencyPicker: View {
    let title: String
    @Binding var selection: String

    var body: some View {
        NavigationLink {
            CurrencyList(title: title, selection: $selection)
        } label: {
            LabeledContent(title, value: selection)
        }
    }
}

/// The web's currency picker: popular currencies as tiles, then every
/// currency with its symbol and name, searchable by code or name.
private struct CurrencyList: View {
    let title: String
    @Binding var selection: String
    @State private var query = ""
    @State private var searchFocused = false
    @Environment(\.dismiss) private var dismiss

    /// The web picker's popular currencies.
    private static let popular = ["USD", "CAD", "EUR", "GBP", "CHF"]

    private var codes: [String] {
        Array(Set(Locale.commonISOCurrencyCodes + [selection])).sorted()
    }

    private var matches: [String] {
        let needle = query.trimmingCharacters(in: .whitespaces)
        guard !needle.isEmpty else { return codes }
        return codes.filter {
            $0.localizedCaseInsensitiveContains(needle)
                || (CurrencyList.name(for: $0)?.localizedCaseInsensitiveContains(needle) ?? false)
        }
    }

    var body: some View {
        List {
            Group {
                if query.isEmpty {
                    Section {
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 8) {
                            ForEach(CurrencyList.popular, id: \.self) { code in
                                tile(selected: code == selection) { choose(code) } label: {
                                    Text(verbatim: code).font(Theme.textBase.weight(.semibold))
                                }
                                .accessibilityLabel(Text(verbatim: CurrencyList.name(for: code) ?? code))
                            }
                            tile(selected: false) { searchFocused = true } label: {
                                Label(L10n.t("ui:currency.more"), ph: "ph-magnifying-glass", size: 18)
                                    .font(Theme.textBase.weight(.semibold))
                            }
                        }
                        .listRowInsets(EdgeInsets())
                        .listRowBackground(Color.clear)
                    } header: {
                        ListSectionTitle(L10n.t("ui:currency.popular"))
                    }
                }
                Section {
                    ForEach(matches, id: \.self) { code in
                        Button { choose(code) } label: { row(code) }
                            .accessibilityAddTraits(code == selection ? .isSelected : [])
                    }
                }
            }
            .themeRows()
        }
        .overlay {
            if matches.isEmpty {
                ContentUnavailableView {
                    EmptyStateLabel(L10n.t("ui:currency.noneFoundShort"), icon: "ph-magnifying-glass")
                }
            }
        }
        .searchable(text: $query, isPresented: $searchFocused, prompt: L10n.t("ui:currency.searchAll"))
        .themePage()
        .navigationTitle(title)
    }

    private func choose(_ code: String) {
        selection = code
        dismiss()
    }

    private func tile(
        selected: Bool,
        action: @escaping () -> Void,
        @ViewBuilder label: () -> some View
    ) -> some View {
        Button(action: action) {
            label()
                .foregroundStyle(Theme.foreground)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background {
                    RoundedRectangle(cornerRadius: 12)
                        .fill(selected ? Theme.primary.opacity(0.1) : Theme.card)
                }
                .overlay {
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(selected ? Theme.primary : Theme.border, lineWidth: 1)
                }
                .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func row(_ code: String) -> some View {
        HStack(spacing: 12) {
            Text(verbatim: CurrencyList.symbol(for: code))
                .font(Theme.textSM.weight(.semibold))
                .lineLimit(1)
                .minimumScaleFactor(0.5)
                .frame(width: 40, height: 40)
                .background(Circle().fill(Theme.secondary))
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: code).font(Theme.textBase.weight(.semibold))
                if let name = CurrencyList.name(for: code) {
                    Text(verbatim: name)
                        .font(Theme.textSM)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                }
            }
            Spacer()
            if code == selection {
                PhIcon("ph-check", size: 18)
            }
        }
        .foregroundStyle(Theme.foreground)
        .contentShape(Rectangle())
    }

    private static func name(for code: String) -> String? {
        Locale.current.localizedString(forCurrencyCode: code)
    }

    /// The currency's symbol in the user's locale where it has one ("$",
    /// "€"), else in a locale that uses the currency ("₹", "¥"), else its code.
    private static func symbol(for code: String) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .currency
        formatter.currencyCode = code
        if let local = formatter.currencySymbol, local != code { return local }
        return homeSymbols[code] ?? code
    }

    /// The shortest symbol each currency has in a locale that uses it.
    private static let homeSymbols: [String: String] = {
        var symbols: [String: String] = [:]
        let formatter = NumberFormatter()
        formatter.numberStyle = .currency
        for identifier in Locale.availableIdentifiers {
            let locale = Locale(identifier: identifier)
            guard let code = locale.currency?.identifier else { continue }
            formatter.locale = locale
            guard let symbol = formatter.currencySymbol, symbol != code else { continue }
            if let known = symbols[code], known.count <= symbol.count { continue }
            symbols[code] = symbol
        }
        return symbols
    }()
}
