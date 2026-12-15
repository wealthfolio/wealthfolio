import Foundation

/// How a figure splits into rolling digits and which way each digit turns,
/// for the app's `RollingNumber`. The motion follows the web's NumberFlow.
public enum DigitRoll {
    /// A digit, or a run of anything else (sign, separators, currency).
    public struct Piece: Equatable, Sendable {
        public let digit: Int?
        public var text: String
        /// Where it sits in the clean text, in UTF-16 units.
        public var range: Range<Int>
    }

    /// The text without its direction marks, which take no room, and its
    /// pieces in reading order. Only the digits 0 to 9 roll: other numerals
    /// stay with the characters around them and change in place.
    public static func pieces(of text: String) -> (clean: String, pieces: [Piece]) {
        let marks: Set<Unicode.Scalar> = [
            "\u{2066}", "\u{2067}", "\u{2068}", "\u{2069}", "\u{200E}", "\u{200F}", "\u{061C}",
        ]
        let clean = String(String.UnicodeScalarView(text.unicodeScalars.filter { !marks.contains($0) }))
        var pieces: [Piece] = []
        var index = 0
        for character in clean {
            let end = index + character.utf16.count
            if let ascii = character.asciiValue, (48...57).contains(ascii) {
                pieces.append(Piece(digit: Int(ascii) - 48, text: String(character), range: index..<end))
            } else if let last = pieces.last, last.digit == nil {
                pieces[pieces.count - 1].text.append(character)
                pieces[pieces.count - 1].range = last.range.lowerBound..<end
            } else {
                pieces.append(Piece(digit: nil, text: String(character), range: index..<end))
            }
            index = end
        }
        return (clean, pieces)
    }

    /// Where a wheel of digits turns from and to, counted in digits from the
    /// first 0. It turns upwards when the value grew and downwards when it
    /// shrank, passing 9 to 0 on the way if it has to; with no trend it goes
    /// the short way. Either end can lie past 9, so the wheel carries the
    /// digits twice. `shown` is where the wheel is now, which is between two
    /// digits when a roll is under way.
    public static func turn(from shown: Double, to digit: Int, trend: Double) -> (from: Double, to: Double) {
        var from = shown.truncatingRemainder(dividingBy: 10)
        if from < 0 { from += 10 }
        var to = Double(digit)
        if trend > 0 {
            if to < from { to += 10 }
        } else if trend < 0 {
            if to > from { from += 10 }
        } else if to - from > 5 {
            from += 10
        } else if from - to > 5 {
            to += 10
        }
        return (from, to)
    }
}
