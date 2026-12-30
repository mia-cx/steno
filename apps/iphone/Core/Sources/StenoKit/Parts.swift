import Foundation
@_exported import StenoPhone
@_exported import StenoStatus

/// What the microphone gives, in the order in which it happens.
public enum Sound: Sendable {
    /// 16 kHz, mono.
    case samples([Float])
    /// Something else took the microphone, such as a phone call or Siri.
    case paused
    /// Steno has it again, after this many seconds.
    case resumed(after: Double)
}

public protocol Microphone: Sendable {
    /// Starts at once. The stream ends after `stop`, or by itself when iOS takes the microphone away for good.
    func start() async throws -> AsyncStream<Sound>
    func stop() async
}

/// The owner didn't allow Steno to use the microphone.
public struct MicrophoneNotAllowed: Error {
    public init() {}
}

public enum LoadStep: Sendable {
    case downloading(Double)
    case preparing
}

/// The models that hear words, tell Speakers apart, and hear whether anybody talks. They do what a ``Step`` says.
public protocol SpeechModels: Sendable {
    var isDownloaded: Bool { get async }
    /// Loads what isn't loaded yet, and downloads it first. A Memo doesn't need the model that tells Speakers apart, which
    /// takes longest.
    func load(tellsSpeakersApart: Bool, step: @escaping @Sendable (LoadStep) -> Void) async throws
    /// Gives back the memory.
    func unload() async

    /// Also says how many samples it has worked through since the first.
    func hearWords(_ samples: [Float], isFirst: Bool, isLast: Bool) async throws -> (tokens: [Token], until: UInt64)
    func hearSpeakers(_ samples: [Float], isFirst: Bool, isLast: Bool) async throws -> [Float]
    func hearVoice(_ samples: [Float], isFirst: Bool) async throws -> [Float]
}

/// The language model that cleans text.
public protocol CleaningModel: Sendable {
    /// False when the owner turned Apple Intelligence off, or while it still downloads.
    var isAvailable: Bool { get }
    /// Throws ``HeldBack`` when it has to be asked again later.
    func answer(_ prompt: String, instructions: String) async throws -> String
}

/// iOS holds back the language model of an app that isn't open.
public struct HeldBack: Error {
    public init() {}
}

/// Keeps the keys of the Obsidian vaults that may start a recording.
public protocol Permissions: Sendable {
    func allowedKeys() -> Set<String>
    func allow(_ keys: Set<String>) throws
}

/// What the app asks of iOS.
@MainActor public protocol Phone: AnyObject {
    /// Whether the app is on screen. Only then can it open another one.
    var isOpen: Bool { get }
    /// False when no app takes this link.
    func open(_ link: URL) async -> Bool
    /// iOS only lets a recording start in the background when this shows, and stops one when it goes away.
    func show(_ status: Status?) async
    /// Asks for a little more time after a recording, for when the app isn't open. When that isn't enough, it shows that Steno
    /// has to be opened.
    func finishInBackground(_ work: @escaping @MainActor () async -> Void)
}

/// Rust calls read and write files, so they stay away from the main thread.
@concurrent func away<T: Sendable>(_ work: @Sendable () throws -> T) async throws -> T { try work() }
