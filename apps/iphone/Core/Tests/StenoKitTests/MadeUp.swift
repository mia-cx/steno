import Foundation
import StenoKit
import Testing

/// Sound that says which moment it is: every two samples hold the low and the high part of their own place. So the made-up
/// models know what they hear, also after it was encrypted, stored and read again.
func sound(_ from: Double, _ to: Double) -> [Float] {
    (moment(from)..<moment(to)).map { place in
        (place % 2 == 0 ? Float(place / 2 % 32_000) : -Float(place / 2 / 32_000 + 1)) / 32_767
    }
}

func moment(_ seconds: Double) -> Int { Int((seconds * 16_000).rounded()) }

private func moment(of samples: ArraySlice<Float>) -> Int {
    let code = samples.prefix(3).map { Int(($0 * 32_767).rounded()) }
    let skipped = code[0] < 0 ? 1 : 0
    return 2 * (code[skipped] + 32_000 * (-code[skipped + 1] - 1)) - skipped
}

/// What people say at which moment, and who talks from when to when, in seconds.
struct Room {
    var words: [(text: String, start: Double, end: Double)] = []
    var talking: [(who: Int, start: Double, end: Double)] = []
}

struct ModelFailed: Error {}

actor MadeUpSpeech: SpeechModels {
    let room: Room
    private(set) var isDownloaded: Bool
    /// Loading waits until this opens.
    private var isOpen: Bool
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var failures: Int
    /// Giving back the memory waits until this opens.
    private var isUnloading = false
    private var slowUnload: CheckedContinuation<Void, Never>?
    private var (began, heard, given) = (0, 0, 0)

    init(_ room: Room, isLoaded: Bool = true, isDownloaded: Bool = true, failures: Int = 0) {
        (self.room, isOpen, self.isDownloaded, self.failures) = (room, isLoaded, isDownloaded, failures)
    }

    func finishLoading() {
        isOpen = true
        waiting.forEach { $0.resume() }
        waiting = []
    }

    func load(tellsSpeakersApart: Bool, step: @escaping @Sendable (LoadStep) -> Void) async {
        if !isOpen { await withCheckedContinuation { waiting.append($0) } }
        isDownloaded = true
    }

    func unload() async {
        if isUnloading { await withCheckedContinuation { slowUnload = $0 } }
    }
    func unloadSlowly() { isUnloading = true }
    var waitsForUnload: Bool { slowUnload != nil }
    func finishUnloading() {
        isUnloading = false
        slowUnload?.resume()
    }

    func hearWords(_ samples: [Float], isFirst: Bool, isLast: Bool) throws -> (tokens: [Token], until: UInt64) {
        if isFirst {
            began = samples.isEmpty ? 0 : moment(of: samples[...])
            (heard, given) = (0, began)
        } else if failures > 0 {
            failures -= 1
            throw ModelFailed()
        }
        heard += samples.count
        // The last two seconds can still change, until nothing follows.
        let known = isLast ? heard : max(0, heard - 32_000)
        let until = began + known
        let new = room.words.filter { given <= moment($0.start) && moment($0.start) < until }
        given = max(given, until)
        let tokens = new.map { word in
            Token(text: word.text, start: UInt64(moment(word.start) - began), end: UInt64(moment(word.end) - began))
        }
        return (tokens, UInt64(known))
    }

    func hearSpeakers(_ samples: [Float], isFirst: Bool, isLast: Bool) -> [Float] {
        guard !samples.isEmpty else { return [] }
        let first = moment(of: samples[...])
        return (0..<samples.count / 160).flatMap { frame in
            let now = first + frame * 160
            return (0..<8).map { voice -> Float in
                room.talking.contains { $0.who == voice && moment($0.start) <= now && now < moment($0.end) } ? 0.9 : 0.05
            }
        }
    }

    func hearVoice(_ samples: [Float], isFirst: Bool) -> [Float] {
        stride(from: 0, to: samples.count, by: 4_096).map { start in
            let now = moment(of: samples[start...])
            return room.words.contains { moment($0.start) < now + 4_096 && moment($0.end) > now } ? 0.9 : 0.1
        }
    }
}

final class MadeUpMicrophone: Microphone, @unchecked Sendable {
    private(set) var sounds: AsyncStream<Sound>.Continuation?
    let isAllowed: Bool

    init(isAllowed: Bool = true) { self.isAllowed = isAllowed }

    func start() async throws -> AsyncStream<Sound> {
        guard isAllowed else { throw MicrophoneNotAllowed() }
        let (stream, continuation) = AsyncStream.makeStream(of: Sound.self)
        sounds = continuation
        return stream
    }

    func stop() async { sounds?.finish() }

    func hear(_ from: Double, _ to: Double) { sounds?.yield(.samples(sound(from, to))) }
}

final class MadeUpCleaner: CleaningModel, @unchecked Sendable {
    var isAvailable = true
    var isHeldBack = false
    private(set) var asked = 0

    func answer(_ prompt: String, instructions: String) async throws -> String {
        asked += 1
        if isHeldBack { throw HeldBack() }
        // Everything after the last line break is the piece itself.
        let piece = prompt.split(separator: "\n").last.map(String.init) ?? ""
        return piece.prefix(1).uppercased() + piece.dropFirst() + "."
    }
}

@MainActor final class MadeUpPhone: Phone {
    var isOpen = true
    var hasObsidian = true
    /// What the Obsidian plugin does with a link, if it is there and answers.
    var obsidian: ((URL) async -> Void)?
    private(set) var opened: [URL] = []
    private(set) var phases: [Status.Phase?] = []

    func open(_ link: URL) async -> Bool {
        opened.append(link)
        guard hasObsidian else { return false }
        await obsidian?(link)
        return true
    }

    func show(_ status: Status?) async {
        if phases.last != status?.phase || phases.isEmpty { phases.append(status?.phase) }
    }

    func finishInBackground(_ work: @escaping @MainActor () async -> Void) { Task { await work() } }
}

final class Keys: KeyStore, @unchecked Sendable {
    private var keys: [String: Data] = [:]

    func read(name: String) throws(KeyError) -> Data {
        guard let key = keys[name] else { throw .Missing }
        return key
    }

    func write(name: String, key: Data) throws(KeyError) { keys[name] = key }
}

final class MadeUpPermissions: Permissions, @unchecked Sendable {
    private var keys: Set<String> = []
    /// Nobody can read them then.
    var isLocked = false
    func allowedKeys() -> Set<String> { isLocked ? [] : keys }
    func allow(_ keys: Set<String>) { self.keys = keys }
}

/// A phone with made-up parts and a real store.
@MainActor final class World {
    private let folder = URL.temporaryDirectory.appending(path: "steno-test-\(UUID().uuidString)")
    private let keys = Keys()
    let microphone: MadeUpMicrophone
    let speech: MadeUpSpeech
    let cleaner = MadeUpCleaner()
    let phone = MadeUpPhone()
    let permissions = MadeUpPermissions()
    /// How long the app waits before it tries something again.
    var retry = Duration.milliseconds(20)

    init(_ speech: MadeUpSpeech, microphone: MadeUpMicrophone = MadeUpMicrophone()) {
        (self.speech, self.microphone) = (speech, microphone)
    }

    isolated deinit { try? FileManager.default.removeItem(at: folder) }

    func open() throws -> Steno { try Steno.open(folder: folder.path, keys: keys) }

    /// Starts the app, as if for the first time or after iOS ended it.
    func start(waits: Bool = true) async throws -> Desk {
        let desk = try desk()
        let beginning = Task { await desk.begin() }
        if waits { await beginning.value }
        return desk
    }

    /// The app before it has begun. With a store that is open already, it's the same app started again.
    func desk(_ steno: Steno? = nil) throws -> Desk {
        Desk(steno: try steno ?? open(), microphone: microphone, speech: speech, cleaner: cleaner, permissions: permissions, phone: phone,
            retry: retry)
    }
}

extension Desk {
    var memos: [Memo] {
        entries.compactMap { if case .memo(let memo) = $0 { memo } else { nil } }
    }
}

/// Waits until something is true, and fails when that takes too long.
@MainActor func eventually(_ what: Comment, _ isTrue: () -> Bool) async {
    for _ in 0..<1_000 where !isTrue() { try? await Task.sleep(for: .milliseconds(10)) }
    #expect(isTrue(), what)
}
