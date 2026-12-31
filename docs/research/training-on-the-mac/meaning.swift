// Apple's embeddings for `evaluate`: `swiftc -O meaning.swift -o meaning`. A JSON text on each line in, its numbers out.
// It chooses as StenoTab did: by the language of the text, and English when macOS has none for that.
import Foundation
import NaturalLanguage

var known: [NLLanguage: NLEmbedding?] = [:]

func embedding(_ language: NLLanguage) -> NLEmbedding? {
    if let found = known[language] { return found }
    let found = NLEmbedding.sentenceEmbedding(for: language)
    known[language] = .some(found)
    return found
}

while let line = readLine() {
    let text = try JSONDecoder().decode(String.self, from: Data(line.utf8))
    let end = String(text.suffix(1_500)).trimmingCharacters(in: .whitespacesAndNewlines)
    let language = NLLanguageRecognizer.dominantLanguage(for: end) ?? .english
    let vector = (embedding(language) ?? embedding(.english))?.vector(for: end) ?? []
    print("[" + vector.map { String(Float($0)) }.joined(separator: ",") + "]")
    fflush(stdout)
}
