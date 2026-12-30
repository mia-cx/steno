import Foundation
import Observation

/// One Memo or Call while it is recorded, heard and cleaned, for a screen to show.
@MainActor @Observable
public final class Session: Identifiable {
    public nonisolated let recording: Recording
    public let startedAt: Date
    public let isMemo: Bool
    public package(set) var lines: [Line] = []
    /// Words that can still change.
    public package(set) var pending = ""
    public package(set) var isRecording: Bool
    /// Whether something else has the microphone.
    public package(set) var isPaused = false
    /// Whether the models have heard everything.
    public package(set) var isHeard = false
    public package(set) var isFinished = false

    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private var changes = 0

    package init(_ recording: Recording, startedAt: Date, isRecording: Bool) {
        (self.recording, self.startedAt, self.isRecording) = (recording, startedAt, isRecording)
        isMemo = recording.memoId() != nil
    }

    /// Everything there is after a start or an error. The rest is heard again.
    func start(with heard: Heard) {
        lines = []
        take(heard)
    }

    func take(_ heard: Heard) {
        for line in heard.lines {
            if Int(line.number) < lines.count { lines[Int(line.number)] = line } else { lines.append(line) }
        }
        if let pending = heard.pending { self.pending = pending }
        changed()
    }

    /// Wakes everybody who waits for more sound, more words or the end.
    func changed() {
        changes += 1
        waiting.forEach { $0.resume() }
        waiting = []
    }

    /// How often something changed. Read it before looking at anything, so that no change is missed in between.
    var version: Int { changes }

    func change(since version: Int) async {
        guard version == changes else { return }
        await withCheckedContinuation { waiting.append($0) }
    }

    func wait(atMost patience: Duration, until isTrue: (Session) -> Bool) async {
        let end = ContinuousClock.now + patience
        let alarm = Task {
            try await Task.sleep(until: end)
            changed()
        }
        while !isTrue(self), ContinuousClock.now < end { await change(since: version) }
        alarm.cancel()
    }
}
