import Foundation
import NaturalLanguage
import Observation

/// Everything the app does: it records, lets the models hear and clean, and brings Memos to Obsidian. What to hear and what
/// to keep is up to Rust.
@MainActor @Observable
public final class Desk {
    public enum Models: Equatable {
        case missing, downloading(Double), preparing, ready
        case failed
    }

    public struct Asking: Equatable {
        let id: String
        let key: String?

        package init(id: String, key: String?) { (self.id, self.key) = (id, key) }
    }

    public enum Problem: Equatable {
        case microphoneNotAllowed, microphoneFailed, cutOff, diskFull, noObsidian, notSaved
    }

    /// What is recorded now, or was last.
    public package(set) var session: Session?
    public package(set) var models = Models.preparing
    public var problem: Problem?
    public package(set) var entries: [Entry] = []
    /// A link that wants to record, and waits until the owner says whether it may.
    public package(set) var asking: Asking?
    /// Whether the owner let Obsidian start recordings.
    public private(set) var allowsObsidian: Bool
    /// Whether the first look at the store is done, so an empty list means that there is nothing.
    public package(set) var hasEntries = false

    public let steno: Steno
    private let microphone: any Microphone
    private let speech: any SpeechModels
    private let cleaner: any CleaningModel
    private let permissions: any Permissions
    private weak var phone: (any Phone)?
    /// How long to wait before asking a model again.
    private let retry: Duration

    /// What the speech models still have to hear, the oldest first.
    private var queue: [Session] = []
    private var hearing: Task<Void, Never>?
    private var listening: Task<Void, Never>?
    private var isStarting = false
    private var isDelivering = false
    private var deliversAgain = false
    private var loadingAllowed = false
    private var waitingForModels: [CheckedContinuation<Void, Never>] = []

    public init(
        steno: Steno, microphone: any Microphone, speech: any SpeechModels, cleaner: any CleaningModel,
        permissions: any Permissions, phone: any Phone, retry: Duration = .seconds(5)
    ) {
        (self.steno, self.microphone, self.speech, self.cleaner, self.phone) = (steno, microphone, speech, cleaner, phone)
        (self.permissions, self.retry) = (permissions, retry)
        allowsObsidian = !permissions.allowedKeys().isEmpty
    }

    // MARK: Starting the app

    /// Goes on with what an earlier run of the app left behind, and gets the models ready.
    public func begin() async {
        if await speech.isDownloaded { allowLoading() } else { models = .missing }
        for recording in steno.unfinished() { add(Session(recording, startedAt: .now, isRecording: false)) }
        await refresh()
        if queue.isEmpty, loadingAllowed { try? await load(tellsSpeakersApart: true) }
        try? await away { [steno] in try steno.clearOld() }
    }

    /// The owner wants the models, 0.7 GB.
    public func downloadModels() async {
        allowLoading()
        if queue.isEmpty { try? await load(tellsSpeakersApart: true) }
    }

    /// A recording can wait for this already, because a button can start one before the app itself is ready.
    private func allowLoading() {
        loadingAllowed = true
        waitingForModels.forEach { $0.resume() }
        waitingForModels = []
    }

    /// Call this when the app comes on screen.
    public func opened() async {
        lookAtPermissions()
        await refresh()
        await deliverNext()
    }

    /// Call this when the app leaves the screen. iOS ends big apps in the background first.
    public func closed() async {
        if queue.isEmpty, !isRecording { await speech.unload() }
    }

    public func refresh() async {
        guard let entries = try? await away({ [steno] in try steno.history() }) else { return }
        (self.entries, hasEntries) = (entries, true)
    }

    // MARK: Recording

    public var isRecording: Bool { session?.isRecording ?? false }

    /// Starts the microphone at once. The models catch up when they are ready. Without a `destination` the Memo
    /// goes where the owner wants them all. Does nothing when there is a Memo with this name already.
    public func startMemo(id: String = UUID().uuidString, to destination: Destination? = nil) async throws {
        try await start { [steno] in try steno.startMemo(id: id, destination: destination ?? steno.destination()) }
    }

    public func startCall() async throws {
        try await start { [steno] in try steno.startCall() }
    }

    private func start(_ make: @escaping @Sendable () throws -> Recording?) async throws {
        // A second press can come in before the first one has started the microphone.
        guard !isRecording, !isStarting else { return }
        isStarting = true
        defer { isStarting = false }
        problem = nil
        do {
            guard let recording = try await away(make) else { return }
            let session = Session(recording, startedAt: .now, isRecording: true)
            await phone?.show(Status(isMemo: session.isMemo, startedAt: session.startedAt, phase: .recording))
            let sounds: AsyncStream<Sound>
            do { sounds = try await microphone.start() } catch {
                await phone?.show(nil)
                try? await away { [steno] in
                    try recording.stop()
                    if let id = recording.memoId() { try steno.deleteMemo(id: id) }
                    if let id = recording.callId() { try steno.deleteCall(call: id) }
                }
                throw error
            }
            self.session = session
            listening = Task { await save(sounds, of: session) }
            add(session)
        } catch {
            problem =
                switch error {
                case is MicrophoneNotAllowed: .microphoneNotAllowed
                case StenoError.DiskFull: .diskFull
                case is StenoError: .notSaved
                default: .microphoneFailed
                }
            throw error
        }
    }

    /// Puts all sound in the store, and nowhere else. The models read it from there.
    private func save(_ sounds: AsyncStream<Sound>, of session: Session) async {
        let recording = session.recording
        for await sound in sounds {
            do {
                switch sound {
                case .samples(let samples): try await away { try recording.append(samples: samples) }
                case .paused: session.isPaused = true
                case .resumed(let seconds):
                    session.isPaused = false
                    try await away { try recording.pause(seconds: seconds) }
                }
                if problem == .diskFull || problem == .notSaved { problem = nil }
            } catch {
                // Rust still has it in memory, and the next piece tries again.
                problem = Self.problem(for: error)
            }
            if case .samples = sound {} else { await showStatus() }
            session.changed()
        }
        // Without a press on Stop, iOS did it.
        if session.isRecording {
            problem = .cutOff
            await end(session)
        }
    }

    public func stop() async {
        guard let session, session.isRecording else { return }
        session.isRecording = false
        await microphone.stop()
        await listening?.value
        await end(session)
    }

    private func end(_ session: Session) async {
        (session.isRecording, session.isPaused) = (false, false)
        if await !close(session) {
            // Nobody has to wait for this. The models do, because the last sound is still in memory.
            Task { while await !close(session) { try? await Task.sleep(for: retry) } }
        }
        await showStatus()
        await refresh()
        phone?.finishInBackground { [weak self] in await self?.finish(session) }
    }

    /// Writes the last sound. Gives `false` when it has to be tried again, because the disk is full for example.
    private func close(_ session: Session) async -> Bool {
        do {
            try await away { [recording = session.recording] in try recording.stop() }
        } catch StenoError.NotFound {
            // The owner deleted it meanwhile.
        } catch {
            problem = Self.problem(for: error)
            return false
        }
        session.changed()
        return true
    }

    /// Waits until a recording is heard, clean and, when that is possible now, on its way.
    private func finish(_ session: Session) async {
        while !session.isFinished { await session.change(since: session.version) }
    }

    private static func problem(for error: any Error) -> Problem {
        if case StenoError.DiskFull = error { .diskFull } else { .notSaved }
    }

    private func showStatus() async {
        guard let session else { return }
        var phase: Status.Phase? = session.isRecording ? (session.isPaused ? .paused : .recording) : .writing
        if session.isFinished { phase = await waitingMemo() == nil ? nil : .waiting }
        await phone?.show(phase.map { Status(isMemo: session.isMemo, startedAt: session.startedAt, phase: $0) })
    }

    /// The text of the last Memo, for Shortcuts, which iOS stops after half a minute. Without the speech models in time there
    /// is none. Clean-up gets less time, because iOS can hold it back for as long as the app isn't open. Then this gives the
    /// text with only the owner's own words corrected.
    public func textOfLastMemo(hearing: Duration = .seconds(20), cleaning: Duration = .seconds(6)) async -> String? {
        guard let session, session.isMemo, !session.isRecording else { return nil }
        await session.wait(atMost: hearing) { $0.isHeard }
        guard session.isHeard else { return nil }
        await session.wait(atMost: cleaning) { $0.isFinished }
        return session.lines.first?.cleaned
    }

    // MARK: Hearing

    private func add(_ session: Session) {
        queue.append(session)
        Task { await clean(session) }
        if hearing == nil { hearing = Task { await hearAll() } }
    }

    private func hearAll() async {
        repeat {
            // What is recorded now goes first.
            while let session = queue.first(where: \.isRecording) ?? queue.first {
                if await hear(session) { queue.removeAll { $0 === session } }
            }
            if phone?.isOpen == false { await speech.unload() }
            // A new recording can have come in during that.
        } while !queue.isEmpty
        hearing = nil
    }

    /// Does what Rust says. Gives `false` when it isn't done, because a new recording goes first or a model failed. Then the
    /// next time goes on from what is stored.
    private func hear(_ session: Session) async -> Bool {
        let recording = session.recording
        do {
            try await load(tellsSpeakersApart: !session.isMemo)
            session.start(with: try await away { try recording.startHearing() })
            while true {
                if !session.isRecording, queue.contains(where: { $0.isRecording && $0 !== session }) { return false }
                let version = session.version
                switch try await away({ try recording.nextStep() }) {
                case .words(let samples, let isFirst, let isLast):
                    let heard = try await speech.hearWords(samples, isFirst: isFirst, isLast: isLast)
                    session.take(try await away { try recording.hearWords(tokens: heard.tokens, until: heard.until) })
                case .speakers(let samples, let isFirst, let isLast):
                    let levels = try await speech.hearSpeakers(samples, isFirst: isFirst, isLast: isLast)
                    session.take(try await away { try recording.hearSpeakers(levels: levels) })
                case .voice(let samples, let isFirst):
                    let chances = try await speech.hearVoice(samples, isFirst: isFirst)
                    try await away { recording.hearVoice(chances: chances) }
                case .wait:
                    await session.change(since: version)
                case .done(let heard):
                    session.take(heard)
                    session.isHeard = true
                    session.changed()
                    return true
                }
            }
        } catch StenoError.NotFound {
            // The owner deleted it meanwhile.
            session.isFinished = true
            session.changed()
            return true
        } catch {
            if error is StenoError { problem = Self.problem(for: error) } else { models = .failed }
            await speech.unload()
            try? await Task.sleep(for: retry)
            return false
        }
    }

    private func load(tellsSpeakersApart: Bool) async throws {
        if !loadingAllowed { await withCheckedContinuation { waitingForModels.append($0) } }
        if models != .ready { models = .preparing }
        do {
            try await speech.load(tellsSpeakersApart: tellsSpeakersApart) { [weak self] step in
                Task { @MainActor in self?.show(step) }
            }
            models = .ready
        } catch {
            models = .failed
            throw error
        }
    }

    private func show(_ step: LoadStep) {
        // A step can arrive after the end.
        guard models != .ready, models != .failed else { return }
        switch step {
        case .downloading(let part): models = .downloading(part)
        case .preparing: models = .preparing
        }
    }

    // MARK: Cleaning

    private func clean(_ session: Session) async {
        let recording = session.recording
        while true {
            let version = session.version
            if recording.isFinished() || session.isFinished { break }
            guard let piece = recording.nextPiece() else {
                await session.change(since: version)
                continue
            }
            var answer: String?
            if cleaner.isAvailable {
                do {
                    let prompt = recording.prompt(language: Self.language(of: piece))
                    answer = try await cleaner.answer(prompt, instructions: cleaningInstructions())
                } catch is HeldBack {
                    try? await Task.sleep(for: retry)
                    continue
                } catch {
                    // It refuses some texts, and doesn't know every language. Those stay as they were heard.
                }
            }
            while !(await save(answer, in: session)) {
                // Rust has the answer already, so from now on this only writes what could not be written.
                answer = nil
                try? await Task.sleep(for: retry)
            }
        }
        session.isFinished = true
        session.changed()
        await refresh()
        if session === self.session { await showStatus() }
        await deliverNext()
    }

    /// Gives `false` when it has to be tried again, because the disk is full for example.
    private func save(_ answer: String?, in session: Session) async -> Bool {
        do {
            session.take(try await away { [recording = session.recording] in try recording.clean(answer: answer) })
        } catch StenoError.NotFound {
            // The owner deleted it meanwhile.
            session.isFinished = true
        } catch {
            problem = Self.problem(for: error)
            return false
        }
        return true
    }

    private static func language(of text: String) -> String? {
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(text)
        return recognizer.dominantLanguage.flatMap { Locale(identifier: "en").localizedString(forLanguageCode: $0.rawValue) }
    }

    // MARK: Delivering

    public func open(_ link: Link) async {
        switch link {
        case .memo(let id, let key):
            // It would do nothing now, so there is nothing to ask either.
            guard !isRecording else { return }
            if let key, permissions.allowedKeys().contains(key) {
                try? await startMemo(id: id, to: .cursor)
            } else {
                asking = Asking(id: id, key: key)
            }
        case .delivered(let id):
            do {
                try await away { [steno] in try steno.setDelivery(id: id, delivery: .delivered) }
            } catch StenoError.NotFound {
                // Any website can open this link too.
                return
            } catch {
                // Sending it again gets the same answer, and Obsidian doesn't add it twice.
                problem = Self.problem(for: error)
            }
            await refresh()
            // The owner started this one in Obsidian, and wants to write on there.
            if let memo = memo(id), memo.destination == .cursor, memo.delivery == .delivered, let app = URL(string: "obsidian://") {
                _ = await phone?.open(app)
            } else {
                await deliverNext()
            }
        }
    }

    /// The owner lets the vault of this link start recordings, now and from now on. Without a key nothing can be kept, so the
    /// next link asks again.
    public func allow(_ asking: Asking) async {
        self.asking = nil
        if let key = asking.key { keep(permissions.allowedKeys().union([key])) }
        try? await startMemo(id: asking.id, to: .cursor)
    }

    public func deny() { asking = nil }

    /// Takes the permission back, for every vault.
    public func forbidObsidian() { keep([]) }

    private func keep(_ keys: Set<String>) {
        do { try permissions.allow(keys) } catch { problem = .notSaved }
        lookAtPermissions()
    }

    /// Nobody can read the keys while the phone is locked, and a button on the Lock Screen can start the app then. So this has
    /// to look again when the app opens.
    public func lookAtPermissions() { allowsObsidian = !permissions.allowedKeys().isEmpty }

    public func memo(_ id: String) -> Memo? {
        for case .memo(let memo) in entries where memo.id == id { return memo }
        return nil
    }

    private func waitingMemo() async -> Memo? {
        await refresh()
        for case .memo(let memo) in entries.reversed()
        where memo.isFinished && memo.delivery == .waiting && !memo.cleaned.isEmpty { return memo }
        return nil
    }

    /// Brings the oldest Memo that still waits to Obsidian. That one's answer brings the next.
    ///
    /// Opening the app and finishing a Memo both ask for this. When that happens at the same time, one of them does it, or
    /// the same Memo would go there twice.
    private func deliverNext() async {
        deliversAgain = true
        guard !isDelivering else { return }
        isDelivering = true
        defer { isDelivering = false }
        while deliversAgain {
            deliversAgain = false
            guard phone?.isOpen == true, !isRecording, !isStarting, let memo = await waitingMemo() else { continue }
            await send(memo)
        }
    }

    /// Also for the button that sends it again. The plugin doesn't add the same Memo twice.
    public func send(_ memo: Memo) async {
        guard let link = memo.link else { return }
        // First, because the answer can come before `open` returns, and only counts for a Memo that was sent. So without
        // this the same Memo would go there again and again.
        do {
            try await away { [steno] in try steno.setDelivery(id: memo.id, delivery: .sent) }
        } catch {
            problem = Self.problem(for: error)
            return
        }
        let isThere = await phone?.open(link)
        await refresh()
        if isThere == false { problem = .noObsidian }
        if session?.isFinished == true { await showStatus() }
    }

    // MARK: Changing

    public func delete(_ entry: Entry) async {
        do {
            try await away { [steno] in
                switch entry {
                case .memo(let memo): try steno.deleteMemo(id: memo.id)
                case .call(let call): try steno.deleteCall(call: call.id)
                }
            }
        } catch { problem = Self.problem(for: error) }
        await refresh()
    }
}
