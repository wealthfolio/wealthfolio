import Foundation

/// Which bundled logo files a ticker may have, in lookup order. A port of
/// `resolveTickerLogoFilenames` in `packages/ui/src/lib/ticker-logo.ts`: the
/// exact market logo first, then provider-suffix aliases, then the bare symbol.
/// Names are relative to the `ticker-logos` folder, without `.png`.
public enum TickerLogo {
    private static let providerSuffixToMic: [String: String] = [
        "AS": "XAMS", "AX": "XASX", "DE": "XETR", "L": "XLON",
        "NZ": "XNZE", "PA": "XPAR", "T": "XTKS", "TO": "XTSE",
    ]

    public static func filenames(symbol: String?, exchangeMic: String?, instrumentType: String?) -> [String] {
        guard let symbol = normalizedSymbol(symbol) else { return [] }
        var names: [String] = []
        func add(_ name: String) {
            if !name.isEmpty, !names.contains(name) { names.append(name) }
        }

        if isCrypto(instrumentType) {
            add("crypto/\(filenameSymbol(symbol))")
            if let pair = symbol.wholeMatch(of: #/(.+)-([A-Z]{3,5})/#) {
                add("crypto/\(filenameSymbol(String(pair.1)))")
            }
            return names
        }

        let canonical = symbol.wholeMatch(of: #/(.*)-([A-Z0-9]{4})/#)
        if canonical != nil {
            add(symbol)
        } else if let mic = normalizedMic(exchangeMic) {
            add("\(filenameSymbol(symbol))-\(mic)")
        } else {
            add(filenameSymbol(symbol))
        }

        if let dot = symbol.lastIndex(of: "."), dot != symbol.startIndex,
           symbol.index(after: dot) != symbol.endIndex {
            let base = filenameSymbol(String(symbol[..<dot]))
            if let mic = providerSuffixToMic[String(symbol[symbol.index(after: dot)...])], !base.isEmpty {
                add("\(base)-\(mic)")
                add(base)
            }
        }

        add(canonical.map { String($0.1) } ?? filenameSymbol(symbol))
        return names
    }

    static func normalizedSymbol(_ symbol: String?) -> String? {
        guard let value = symbol?.trimmingCharacters(in: .whitespaces).uppercased(),
              !value.isEmpty, !value.contains(".."), !value.contains("/"), !value.contains("\\"),
              value.wholeMatch(of: #/[A-Z0-9$^._:\-]+/#) != nil
        else { return nil }
        return value
    }

    private static func normalizedMic(_ mic: String?) -> String? {
        guard let value = mic?.trimmingCharacters(in: .whitespaces).uppercased(),
              value.wholeMatch(of: #/[A-Z0-9]{4}/#) != nil
        else { return nil }
        return value
    }

    private static func filenameSymbol(_ symbol: String) -> String {
        symbol
            .replacing(#/[.^_:]+/#, with: "-")
            .replacing(#/-+/#, with: "-")
    }

    private static func isCrypto(_ type: String?) -> Bool {
        let value = type?.trimmingCharacters(in: .whitespaces).uppercased()
        return value == "CRYPTO" || value == "CRYPTOCURRENCY"
    }
}
