// Cleans a transcript that `check` or the app made, as the app does, and prints what the model wanted to change.
// usage: clean <transcript.json> [term from the dictionary]...
import CallCore
import Foundation

guard Cleaner.isAvailable else { fatalError("Turn on Apple Intelligence.") }
let transcript = try JSONDecoder().decode(Transcript.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
var lists = WordLists()
lists.dictionary = Array(CommandLine.arguments.dropFirst(2))
let cleaner = Cleaner(lists: lists)
var (context, times): ([String], [Double]) = ([], [])
for line in transcript.lines {
    var words = line.text.split(separator: " ")
    while !words.isEmpty {
        let count = Pieces.next(words, isFinished: true)
        let heard = words.prefix(count).joined(separator: " ")
        let piece = lists.correct(heard)
        if piece != heard { print("  list [\(heard)] -> [\(piece)]") }
        words.removeFirst(count)
        let started = Date()
        do {
            let cleaned = try await cleaner.clean(piece, after: context.suffix(6).joined(separator: "\n"))
            times.append(Date().timeIntervalSince(started))
            for change in cleaned.changes { print(change.isAllowed ? "  took" : "UNDONE", "[\(change.from)] -> [\(change.to)]") }
            context.append("Speaker \(line.speaker + 1): \(cleaned.text)")
        } catch {
            print("FAILED", error)
            context.append("Speaker \(line.speaker + 1): \(piece)")
        }
    }
}
print("---\n" + context.joined(separator: "\n"))
print("--- \(times.count) pieces, median \(times.sorted()[times.count / 2]) s, longest \(times.max() ?? 0) s")
