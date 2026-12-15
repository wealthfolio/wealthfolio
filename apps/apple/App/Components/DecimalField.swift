import SwiftUI
import WealthfolioKit

/// A row for typing a decimal. It opens on the stored value with every digit
/// and reads what is typed in the app's number format; only an edit by the
/// user changes the value.
///
/// Text that is not a number is marked and reported through `isInvalid`, and
/// the value stays as it was: the screen keeps Save off until it is put right.
struct DecimalField: View {
    let title: String
    @Binding var value: Decimal?
    @Binding var isInvalid: Bool
    let locale: Locale
    @State private var draft: DecimalDraft

    init(_ title: String, value: Binding<Decimal?>, isInvalid: Binding<Bool>, locale: Locale) {
        self.title = title
        _value = value
        _isInvalid = isInvalid
        self.locale = locale
        _draft = State(initialValue: DecimalDraft(value.wrappedValue, locale: locale))
    }

    var body: some View {
        // A filled TextField hides its title, so label the row.
        LabeledContent(title) {
            VStack(alignment: .trailing, spacing: 2) {
                TextField(title, text: Binding(get: { draft.text }, set: { edit($0) }))
                    #if os(iOS)
                    .keyboardType(keyboard)
                    #endif
                    .multilineTextAlignment(.trailing)
                if draft.isInvalid {
                    Text(L10n.t("native:invalid_number"))
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.destructive)
                }
            }
        }
        .onChange(of: value) { _, newValue in
            // Changed from outside the field: show the new value.
            guard !draft.isInvalid, !draft.holds(newValue) else { return }
            draft = DecimalDraft(newValue, locale: locale)
        }
        .onDisappear { isInvalid = false }
    }

    private func edit(_ text: String) {
        guard let entry = draft.type(text, locale: locale) else { return }
        switch entry {
        case .blank:
            value = nil
            isInvalid = false
        case .value(let number):
            value = number
            isInvalid = false
        case .invalid:
            isInvalid = true
        }
    }

    #if os(iOS)
    /// The decimal pad types the device's decimal mark. When the app's number
    /// format uses another, the fuller keyboard has both.
    private var keyboard: UIKeyboardType {
        locale.decimalSeparator == Locale.current.decimalSeparator ? .decimalPad : .numbersAndPunctuation
    }
    #endif
}
