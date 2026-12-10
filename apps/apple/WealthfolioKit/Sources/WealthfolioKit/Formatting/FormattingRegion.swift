import Foundation

/// The Region & formats setting: whose conventions write numbers and dates.
/// Mirrors the web's `FORMATTING_REGION_OPTIONS` and
/// `FORMATTING_REGION_LOCALES` (packages/ui/src/lib/formatting.ts); the core
/// validates the stored value against the same list.
public enum FormattingRegion {
    public static let system = "system"

    /// Setting value, its label key under `settings:formattingRegion.options`,
    /// and the locale it formats with, in the web's order.
    public static let options: [(region: String, labelKey: String, locale: String?)] = [
        (system, "system", nil),
        ("CA", "canada", "en-CA"),
        ("US", "unitedStates", "en-US"),
        ("GB", "unitedKingdom", "en-GB"),
        ("IN", "india", "en-IN"),
        ("FR", "france", "fr-FR"),
        ("DE", "germany", "de-DE"),
        ("AT", "austria", "de-AT"),
        ("CH", "switzerland", "de-CH"),
        ("ES", "spain", "es-ES"),
        ("MX", "mexico", "es-MX"),
        ("BR", "brazil", "pt-BR"),
        ("PT", "portugal", "pt-PT"),
        ("CN", "china", "zh-CN"),
        ("TW", "taiwan", "zh-TW"),
        ("JP", "japan", "ja-JP"),
        ("KR", "southKorea", "ko-KR"),
        ("IT", "italy", "it-IT"),
        ("RO", "romania", "ro-RO"),
        ("BG", "bulgaria", "bg-BG"),
    ]

    /// The locale a setting formats with: the device's for "system" or an
    /// unknown value.
    public static func locale(for setting: String?) -> Locale {
        guard let identifier = options.first(where: { $0.region == setting })?.locale else {
            return .current
        }
        return Locale(identifier: identifier)
    }
}
