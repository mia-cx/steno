import CallCore
import Foundation
import Observation

/// Cleans the turns of one recording while it goes on. The raw transcript never changes: this keeps its own text for the
/// start of every turn, and what follows shows as it was heard.
@MainActor @Observable
final class Cleaning {
    private struct Turn {
        /// How many words of the raw text are done.
        var words = 0
        var text = ""
    }

    struct Report: Codable {
        var pieces = 0
        var seconds = 0.0
        var longest = 0.0
        /// What the model wanted to change but wasn't allowed to.
        var undone = 0
        var failures: [String] = []
    }

    private static let turnsOfContext = 4
    private static let secondsBeforeRetry = 5.0

    private(set) var report = Report()
    private var turns: [Int: Turn] = [:]
    private var transcript = Transcript()
    private var isFinished = false
    private var work: Task<Void, Never>?
    private let lists: WordLists
    /// Text replacements are for what the owner dictates, not for a conversation.
    private let isJustMe: Bool

    init(lists: WordLists, isJustMe: Bool) { (self.lists, self.isJustMe) = (lists, isJustMe) }

    func update(_ transcript: Transcript, isFinished: Bool = false) {
        (self.transcript, self.isFinished) = (transcript, isFinished)
        if work == nil { work = Task { await cleanAll() } }
    }

    func stop() { work?.cancel() }

    /// Waits until everything so far is clean.
    func finish() async { await work?.value }

    func text(of line: Line) -> String {
        let turn = turns[line.id] ?? Turn()
        let rest = line.text.split(separator: " ").dropFirst(turn.words).joined(separator: " ")
        let text = [turn.text, lists.correct(rest)].filter { !$0.isEmpty }.joined(separator: " ")
        return isJustMe ? lists.expand(text) : text
    }

    private func cleanAll() async {
        defer { work = nil }
        guard Cleaner.isAvailable else {
            report.failures = ["Apple Intelligence isn't available"]
            return
        }
        let cleaner = Cleaner(lists: lists)
        while !Task.isCancelled, let (line, piece, count) = nextPiece() {
            let started = Date()
            var cleaned = piece
            do {
                let result = try await cleaner.clean(piece, after: context(before: line))
                cleaned = result.text
                report.undone += result.changes.filter { !$0.isAllowed }.count
            } catch {
                report.failures.append("\(error)")
                if Cleaner.canRetry(after: error) {
                    try? await Task.sleep(for: .seconds(Self.secondsBeforeRetry))
                    continue
                }
            }
            let seconds = Date().timeIntervalSince(started)
            report.pieces += 1
            report.seconds += seconds
            report.longest = max(report.longest, seconds)
            var turn = turns[line.id] ?? Turn()
            turn.words += count
            turn.text = [turn.text, cleaned].filter { !$0.isEmpty }.joined(separator: " ")
            turns[line.id] = turn
        }
    }

    private func nextPiece() -> (line: Line, piece: String, count: Int)? {
        for line in transcript.lines {
            let words = Array(line.text.split(separator: " ").dropFirst(turns[line.id]?.words ?? 0))
            let count = Pieces.next(words, isFinished: isFinished || line.id != transcript.lines.last?.id)
            if count > 0 { return (line, lists.correct(words.prefix(count).joined(separator: " ")), count) }
        }
        return nil
    }

    private func context(before line: Line) -> String {
        transcript.lines.prefix(line.id + 1).suffix(Self.turnsOfContext).compactMap { earlier in
            turns[earlier.id].map { "Speaker \(earlier.speaker + 1): \($0.text)" }
        }.joined(separator: "\n")
    }
}
