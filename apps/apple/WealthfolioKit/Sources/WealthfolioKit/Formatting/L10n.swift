import Foundation

/// Looks up strings generated from the web app's locale files
/// (`scripts/generate-string-catalog.py`). Keys use the web form
/// `namespace:dotted.path`; native-only strings use `native:…`.
///
/// Placeholders were converted to positional specifiers in English order, so
/// arguments are passed in the order the English text names them. `count`
/// is always an integer (`%lld`) and selects the plural form.
public enum L10n {
    /// The bundle holding `Localizable.xcstrings` (the app bundle).
    nonisolated(unsafe) public static var bundle: Bundle = .main

    public static func t(_ key: String) -> String {
        let value = NSLocalizedString(key, tableName: nil, bundle: bundle, value: key, comment: "")
        // A key missing from the user's language falls back to English.
        return value == key ? english(key) : value
    }

    /// The name of a record the app ships with. Its English name under `key`
    /// is translated; a name the user changed or chose stays as it is.
    public static func builtIn(_ key: String, name: String) -> String {
        english(key) == name ? t(key) : name
    }

    private static func english(_ key: String) -> String {
        guard let path = bundle.path(forResource: "en", ofType: "lproj"), let english = Bundle(path: path)
        else { return key }
        return NSLocalizedString(key, tableName: nil, bundle: english, value: key, comment: "")
    }

    public static func t(_ key: String, _ arguments: any CVarArg...) -> String {
        String(format: t(key), locale: Locale.current, arguments: arguments)
    }

    /// For keys with plural variations: `count` is the first English
    /// placeholder in every plural key the generator emits.
    public static func plural(_ key: String, count: Int, _ arguments: any CVarArg...) -> String {
        String(format: t(key), locale: Locale.current, arguments: [count] + arguments)
    }
}
