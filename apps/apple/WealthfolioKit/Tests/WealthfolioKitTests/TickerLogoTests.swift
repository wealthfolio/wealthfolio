import Testing
@testable import WealthfolioKit

/// Expected lists come from running the web's `resolveTickerLogoFilenames`.
@Suite struct TickerLogoTests {
    @Test(arguments: [
        ("AAPL", "XNAS", "EQUITY", ["AAPL-XNAS", "AAPL"]),
        ("VFV.TO", nil, nil, ["VFV-TO", "VFV-XTSE", "VFV"]),
        ("SHOP-XTSE", nil, nil, ["SHOP-XTSE", "SHOP"]),
        ("BRK.B", nil, nil, ["BRK-B"]),
        ("BTC-USD", nil, "CRYPTO", ["crypto/BTC-USD", "crypto/BTC"]),
        ("^GSPC", nil, nil, ["-GSPC"]),
        ("../x", nil, nil, []),
        (" meta ", "xnas", nil, ["META-XNAS", "META"]),
    ] as [(String, String?, String?, [String])])
    func matchesTheWebResolver(symbol: String, mic: String?, type: String?, expected: [String]) {
        #expect(TickerLogo.filenames(symbol: symbol, exchangeMic: mic, instrumentType: type) == expected)
    }
}
