import Foundation

/// Compares how words sound, roughly, by their letters.
enum Sound {
    /// How alike the consonants of two words have to be, from 0 to 1, to be the same word misheard.
    private static let enough = 0.6

    /// A word without capitals and punctuation.
    static func key(_ word: String) -> String { word.lowercased().filter { $0.isLetter || $0.isNumber } }

    /// Whether these keys can be the same word. Digits always have to be the same.
    static func isAlike(_ a: String, _ b: String) -> Bool {
        a.filter(\.isNumber) == b.filter(\.isNumber) && likeness(consonants(a), consonants(b)) >= enough
    }

    /// 1 for the same letters, and less for every letter that has to change.
    static func likeness(_ a: String, _ b: String) -> Double {
        let (a, b) = (Array(a), Array(b))
        guard !a.isEmpty, !b.isEmpty else { return 0 }
        var row = Array(0...b.count)
        for i in a.indices {
            var corner = row[0]
            row[0] = i + 1
            for j in b.indices { (corner, row[j + 1]) = (row[j + 1], min(row[j + 1] + 1, row[j] + 1, corner + (a[i] == b[j] ? 0 : 1))) }
        }
        return 1 - Double(row[b.count]) / Double(max(a.count, b.count))
    }

    /// Vowels are what speech recognition mixes up most, so they don't count, and neither do double letters.
    private static func consonants(_ word: String) -> String {
        var result = ""
        for letter in word.folding(options: .diacriticInsensitive, locale: nil) where !"aeiouy".contains(letter) && result.last != letter {
            result.append(letter)
        }
        return result
    }
}
