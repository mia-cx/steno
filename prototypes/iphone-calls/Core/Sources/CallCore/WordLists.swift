import Foundation

/// The owner's own words: three lists that each do something else with a transcript.
public struct WordLists: Codable, Equatable, Sendable {
    public struct Pair: Codable, Equatable, Hashable, Identifiable, Sendable {
        public var id = UUID()
        public var from: String
        public var to: String

        public init(from: String, to: String) { (self.from, self.to) = (from, to) }
    }

    /// Names and terms to recognise. The cleaner uses them when something sounds like one.
    public var dictionary: [String] = []
    /// Words that are always wrong, with the right ones.
    public var corrections: [Pair] = []
    /// Short phrases to say, with the longer texts to write.
    public var replacements: [Pair] = []

    public init() {}

    /// Everything that has to be spelled as the owner wrote it.
    var terms: [String] { dictionary + corrections.map(\.to) }

    public func correct(_ text: String) -> String { spellTerms(in: Self.swap(corrections, in: text)) }
    public func expand(_ text: String) -> String { Self.swap(replacements, in: text) }

    /// Writes a term of several words as in the dictionary when one of them was heard right and the others sound like it:
    /// "Sonic 4.5" for "Sonnet 4.5". A term of one word has nothing to compare with, so that's up to the cleaner.
    private func spellTerms(in text: String) -> String {
        var words = text.split(separator: " ").map(String.init)
        for term in terms {
            let parts = term.split(separator: " ").map(String.init)
            guard parts.count > 1, words.count >= parts.count else { continue }
            for start in 0...(words.count - parts.count) {
                let heard = words[start..<(start + parts.count)].map(Sound.key)
                let keys = parts.map(Sound.key)
                guard zip(heard, keys).contains(where: ==), zip(heard, keys).allSatisfy({ $0 == $1 || Sound.isAlike($0, $1) }) else { continue }
                let after = words[start + parts.count - 1].reversed().prefix { ",.?!:;".contains($0) }.reversed()
                words.replaceSubrange(start..<(start + parts.count), with: parts)
                words[start + parts.count - 1] += after
            }
        }
        return words.joined(separator: " ")
    }

    /// Changes whole words only, whatever their capitals. Longer phrases go first, and nothing is changed twice.
    private static func swap(_ pairs: [Pair], in text: String) -> String {
        let pairs = pairs.filter { !$0.from.isEmpty }.sorted { $0.from.count > $1.from.count }
        guard !pairs.isEmpty else { return text }
        let anyOf = pairs.map { NSRegularExpression.escapedPattern(for: $0.from) }.joined(separator: "|")
        guard let pattern = try? NSRegularExpression(pattern: "(?<![\\p{L}\\p{N}])(?:\(anyOf))(?![\\p{L}\\p{N}])", options: .caseInsensitive)
        else { return text }
        var result = text
        for match in pattern.matches(in: text, range: NSRange(text.startIndex..., in: text)).reversed() {
            guard let range = Range(match.range, in: result) else { continue }
            let found = result[range].lowercased()
            if let pair = pairs.first(where: { $0.from.lowercased() == found }) { result.replaceSubrange(range, with: pair.to) }
        }
        return result
    }
}
