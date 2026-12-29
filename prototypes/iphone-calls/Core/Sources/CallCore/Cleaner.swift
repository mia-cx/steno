import Foundation
import FoundationModels
import NaturalLanguage

/// Tidies pieces of a transcript with the system's own language model, which needs no download. It may only fix words
/// that were misheard, punctuation and capitals, and drop hesitations. Any other change is undone.
public struct Cleaner: Sendable {
    /// One change that the model wanted, for checking the rules.
    public struct Change: Sendable {
        public let from: String
        public let to: String
        public let isAllowed: Bool
    }

    private static let rules = """
        You correct a live transcript made by speech recognition. You get a dictionary, the conversation so far and one new piece.
        - Fix words that were misheard: they sound like the right word but make no sense here. When something sounds like a term in the dictionary and that term fits, write the term.
        - Fix punctuation and capitals. Remove stutters and hesitations such as "uh".
        - Keep the speaker's own words, order, tone, language and swearing. Never translate, answer, explain, summarise or add anything.
        - When you aren't sure, leave it as it is.
        Return only the corrected piece.
        """
    private static let hesitations: Set = ["uh", "uhm", "um", "uhh", "eh", "ehm", "euh", "euhm", "hm", "hmm", "like"]
    /// How alike two words have to be, from 0 to 1, to be the same word misheard.
    private static let alike = 0.7
    /// The part of the words that the model may want to change wrongly before the whole piece stays as it was. It then
    /// translated or rewrote it.
    private static let trust = 0.25

    private let lists: WordLists

    public init(lists: WordLists) { self.lists = lists }

    public static var isAvailable: Bool { SystemLanguageModel.default.isAvailable }

    /// The system holds back an app that isn't open, so that a piece can still be cleaned later.
    public static func canRetry(after error: Error) -> Bool {
        if case LanguageModelSession.GenerationError.rateLimited = error { return true }
        return false
    }

    public func clean(_ text: String, after context: String) async throws -> (text: String, changes: [Change]) {
        let model = SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)
        let session = LanguageModelSession(model: model, instructions: Self.rules)
        let prompt = """
            Dictionary: \(lists.terms.isEmpty ? "empty" : lists.terms.joined(separator: ", "))

            Conversation so far:
            \(context)

            New piece\(Self.language(of: text).map { ", in \($0). Answer in \($0)" } ?? ""):
            \(text)
            """
        let answer = try await session.respond(to: prompt, options: GenerationOptions(samplingMode: .greedy))
        return check(answer.content, against: text)
    }

    /// Takes over the changes that are allowed, and keeps the original for the rest.
    func check(_ answer: String, against original: String) -> (text: String, changes: [Change]) {
        let old = original.split(whereSeparator: \.isWhitespace).map(String.init)
        let new = answer.split(whereSeparator: \.isWhitespace).map(String.init)
        var (result, changes): ([String], [Change]) = ([], [])
        var (i, j, isAfterUndone) = (0, 0, false)
        for (nextOld, nextNew) in Self.matches(old.map(Sound.key), new.map(Sound.key)) + [(old.count, new.count)] {
            if i < nextOld || j < nextNew {
                let (from, to) = (Array(old[i..<nextOld]), Array(new[j..<nextNew]))
                let isAllowed = allows(from, to, before: result.last)
                changes.append(Change(from: from.joined(separator: " "), to: to.joined(separator: " "), isAllowed: isAllowed))
                result += isAllowed ? to : from
                // The words next to an undone change were written to go with it, so they stay as they were too.
                if !isAllowed, i > 0 { result[result.count - from.count - 1] = old[i - 1] }
                isAfterUndone = !isAllowed
            }
            if nextNew < new.count { result.append(isAfterUndone ? old[nextOld] : new[nextNew]) }
            isAfterUndone = false
            (i, j) = (nextOld + 1, nextNew + 1)
        }
        let undone = changes.filter { !$0.isAllowed }.map { $0.from.split(separator: " ").count }.reduce(0, +)
        guard Double(undone) <= Double(old.count) * Self.trust else { return (original, changes) }
        return (result.joined(separator: " "), changes)
    }

    private func allows(_ from: [String], _ to: [String], before: String?) -> Bool {
        let (oldKeys, newKeys) = (from.map(Sound.key), to.map(Sound.key))
        if to.isEmpty { return oldKeys.allSatisfy { Self.hesitations.contains($0) || $0 == before.map(Sound.key) } }
        let (oldKey, newKey) = (oldKeys.filter { !Self.hesitations.contains($0) }.joined(), newKeys.joined())
        guard !from.isEmpty else { return false }
        if oldKey == newKey { return true }
        guard oldKey.filter(\.isNumber) == newKey.filter(\.isNumber) else { return false }
        if Sound.likeness(oldKey, newKey) >= Self.alike { return true }
        let isTerm = lists.terms.contains { term in
            let words = Set(term.split(separator: " ").map { Sound.key(String($0)) })
            return newKeys.allSatisfy(words.contains)
        }
        return isTerm && Sound.isAlike(oldKey, newKey)
    }

    private static func language(of text: String) -> String? {
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(text)
        return recognizer.dominantLanguage.flatMap { Locale(identifier: "en").localizedString(forLanguageCode: $0.rawValue) }
    }

    /// The words that stay, as pairs of positions, so that as many as possible do.
    private static func matches(_ a: [String], _ b: [String]) -> [(Int, Int)] {
        var best = [[Int]](repeating: [Int](repeating: 0, count: b.count + 1), count: a.count + 1)
        for i in a.indices.reversed() {
            for j in b.indices.reversed() { best[i][j] = a[i] == b[j] ? best[i + 1][j + 1] + 1 : max(best[i + 1][j], best[i][j + 1]) }
        }
        var (i, j, pairs): (Int, Int, [(Int, Int)]) = (0, 0, [])
        while i < a.count, j < b.count {
            if a[i] == b[j] { pairs.append((i, j)); i += 1; j += 1 } else if best[i + 1][j] >= best[i][j + 1] { i += 1 } else { j += 1 }
        }
        return pairs
    }
}

/// Cuts a turn into pieces to clean while somebody is still talking: whole sentences, but not too few or many words.
public enum Pieces {
    private static let fewest = 25
    private static let most = 60

    /// How many of these words to clean now.
    public static func next(_ words: [Substring], isFinished: Bool) -> Int {
        if isFinished, words.count <= most { return words.count }
        let end = words.prefix(most).lastIndex { $0.last.map(".?!".contains) ?? false }
        if let end, end + 1 >= fewest { return end + 1 }
        return words.count > most ? most : 0
    }
}
