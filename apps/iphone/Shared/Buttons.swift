import ActivityKit
import AppIntents
import StenoStatus

/// What the Live Activity shows.
struct RecordingAttributes: ActivityAttributes {
    typealias ContentState = Status
}

/// The widgets know these actions too, but iOS always runs them in the app. It fills this in when it starts.
@MainActor enum Buttons {
    static var recordMemo: (() async throws -> AfterPress)?
    static var recordCall: (() async throws -> AfterPress)?
    static var stop: (() async -> Void)?
    /// Starts a Memo that goes nowhere by itself, or stops it and gives its text.
    static var memoText: (() async throws -> String?)?

    enum AfterPress { case stay, openSteno }
}

struct RecordMemo: AudioRecordingIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Record Memo"
    static let description = IntentDescription("Starts a Memo. Run it again to stop.")
    static let supportedModes: IntentModes = [.background, .foreground(.dynamic)]

    @MainActor func perform() async throws -> some IntentResult {
        if try await Buttons.recordMemo?() == .openSteno { await open(self) }
        return .result()
    }
}

struct RecordCall: AudioRecordingIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Record Call"
    static let description = IntentDescription("Records the people around your iPhone. Run it again to stop.")
    static let supportedModes: IntentModes = [.background, .foreground(.dynamic)]

    @MainActor func perform() async throws -> some IntentResult {
        _ = try await Buttons.recordCall?()
        return .result()
    }
}

struct StopRecording: LiveActivityIntent {
    static let title: LocalizedStringResource = "Stop Recording"
    static let isDiscoverable = false

    @MainActor func perform() async throws -> some IntentResult {
        await Buttons.stop?()
        return .result()
    }
}

struct RecordMemoAndGetText: AudioRecordingIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Record Memo and Get Text"
    static let description = IntentDescription(
        "Starts a Memo and gives nothing. Run it again to stop, and it gives the text for the next action.")
    static let supportedModes: IntentModes = .background

    @MainActor func perform() async throws -> some IntentResult & ReturnsValue<String?> {
        .result(value: try await Buttons.memoText?())
    }
}

/// Only an open app can bring a Memo to Obsidian. On a locked phone this fails, and then it waits for the next time.
@MainActor private func open(_ intent: some AppIntent) async {
    guard intent.systemContext.currentMode.canContinueInForeground else { return }
    try? await intent.continueInForeground(alwaysConfirm: false)
}
