import Foundation
import Testing
@testable import WealthfolioKit

@Suite struct DigitRollTests {
    @Test func aFigureSplitsIntoDigitsAndTheRunsBetweenThem() {
        let (clean, pieces) = DigitRoll.pieces(of: "+CA$1,204.50")
        #expect(clean == "+CA$1,204.50")
        #expect(pieces.map(\.text) == ["+CA$", "1", ",", "2", "0", "4", ".", "5", "0"])
        #expect(pieces.map(\.digit) == [nil, 1, nil, 2, 0, 4, nil, 5, 0])
        #expect(pieces.map(\.range) == [0..<4, 4..<5, 5..<6, 6..<7, 7..<8, 8..<9, 9..<10, 10..<11, 11..<12])
    }

    @Test func directionMarksAreLeftOut() {
        let (clean, pieces) = DigitRoll.pieces(of: "\u{2066}-12%\u{2069}")
        #expect(clean == "-12%")
        #expect(pieces.map(\.text) == ["-", "1", "2", "%"])
    }

    @Test func onlyTheDigitsZeroToNineRoll() {
        // Arabic-Indic numerals and a hidden amount change in place.
        #expect(DigitRoll.pieces(of: "٣٫٥٪").pieces.map(\.digit) == [nil])
        #expect(DigitRoll.pieces(of: "••••").pieces.map(\.text) == ["••••"])
        #expect(DigitRoll.pieces(of: "").pieces.isEmpty)
    }

    @Test func aGrowingValueTurnsUpwardsThroughZero() {
        #expect(DigitRoll.turn(from: 2, to: 7, trend: 1) == (2, 7))
        #expect(DigitRoll.turn(from: 8, to: 1, trend: 1) == (8, 11))
        #expect(DigitRoll.turn(from: 4, to: 4, trend: 1) == (4, 4))
    }

    @Test func aShrinkingValueTurnsDownwardsThroughNine() {
        #expect(DigitRoll.turn(from: 7, to: 2, trend: -1) == (7, 2))
        #expect(DigitRoll.turn(from: 1, to: 8, trend: -1) == (11, 8))
    }

    @Test func withNoTrendADigitGoesTheShortWay() {
        #expect(DigitRoll.turn(from: 1, to: 8, trend: 0) == (11, 8))
        #expect(DigitRoll.turn(from: 8, to: 1, trend: 0) == (8, 11))
        #expect(DigitRoll.turn(from: 3, to: 6, trend: 0) == (3, 6))
    }

    @Test func aRollUnderWayCarriesOnFromWhereItIs() {
        // Between 9 and the 0 after it, whichever copy of the digits it was on.
        #expect(DigitRoll.turn(from: 19.5, to: 3, trend: 1) == (9.5, 13))
        #expect(DigitRoll.turn(from: 9.5, to: 3, trend: -1) == (9.5, 3))
        // Never off either end of two sets of digits and a zero.
        for shown in stride(from: 0.0, to: 20, by: 0.25) {
            for digit in 0...9 {
                for trend in [-1.0, 0, 1] {
                    let turn = DigitRoll.turn(from: shown, to: digit, trend: trend)
                    #expect(turn.from >= 0 && turn.from < 20 && turn.to >= 0 && turn.to < 20)
                    #expect(Int(turn.to) % 10 == digit)
                    #expect(abs(turn.from.truncatingRemainder(dividingBy: 10) - shown.truncatingRemainder(dividingBy: 10)) < 1e-9)
                }
            }
        }
    }
}
