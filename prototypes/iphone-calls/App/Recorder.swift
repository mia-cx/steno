import AVFoundation
import CallCore
import Observation
import UIKit

/// Records a Call with the iPhone's microphone, sends it through the engine, and keeps what the test needs to know.
/// Every recording gets its own folder in Documents with the audio, the transcript and the measurements, so that a
/// recording is never lost when a model stops.
@MainActor @Observable
final class Recorder {
    enum Models: Equatable {
        case missing, downloading(Double), preparing, ready, failed(String)
    }

    enum Phase {
        case idle, starting, recording, finishing
    }

    /// What the phone did at one moment of a recording.
    struct Sample: Codable {
        var at: Double
        var state: String
        /// Seconds of audio that the models have heard, and how long that took them in total.
        var heard: Double
        var busy: Double
        var words: Int
        var memoryMB: Double
        var battery: Float
        var heat: Int
    }

    struct Result: Codable, Equatable {
        var seconds = 0.0
        var words = 0
        var wordsWhileLocked = 0
        /// Seconds from the tap until the first audio, until the models started on it, and until they had caught up.
        var firstAudioAfter: Double?
        var modelsAfter: Double?
        var caughtUpAfter: Double?
        /// The longest delay in seconds after that.
        var mostBehind = 0.0
        var batteryUsed: Float = 0
        var error: String?
    }

    private struct Piece: Sendable {
        var samples: [Float]
        var at: Date
    }

    private struct Report: Codable {
        var device: String
        var system: String
        var language: String
        var justMe: Bool
        var load: LoadReport
        var result: Result
        var samples: [Sample]
    }

    static let languages = ["auto", "en", "nl", "de", "fr", "es", "it", "pt", "pl"]
    private static let rate = 16_000.0
    private static let secondsBetweenSamples = 5.0
    /// A delay in seconds that counts as live.
    private static let live = 1.0

    private static let openedAt = Date()

    private(set) var phase = Phase.idle
    private(set) var models = Models.missing
    private(set) var problem: String?
    private(set) var transcript = Transcript()
    private(set) var result: Result?
    private(set) var startedAt = Date()
    private(set) var lag = 0.0
    private(set) var language = UserDefaults.standard.string(forKey: "language") ?? "auto"

    /// Whether one person talks, close to the phone.
    var isJustMe = UserDefaults.standard.bool(forKey: "justMe") {
        didSet {
            UserDefaults.standard.set(isJustMe, forKey: "justMe")
            if models != .missing { load() }
        }
    }

    var lists = Recorder.savedLists() {
        didSet { try? JSONEncoder().encode(lists).write(to: Self.listsFile) }
    }
    private(set) var cleaning: Cleaning?

    private static let listsFile = URL.documentsDirectory.appending(path: "words.json")
    private static func savedLists() -> WordLists {
        (try? JSONDecoder().decode(WordLists.self, from: Data(contentsOf: listsFile))) ?? WordLists()
    }

    private let engine = CallEngine()
    private let audio = AVAudioEngine()
    private let folderForModels = URL.applicationSupportDirectory.appending(path: "Models")
    private var loadReport = LoadReport()
    private var samples: [Sample] = []
    private var folder = URL.documentsDirectory
    private var input: AsyncStream<Piece>.Continuation?
    private var hearing: Task<Void, Never>?
    private var loading: Task<LoadReport, Error>?
    private var startBattery: Float = 0
    private var captured = 0.0
    private var heard = 0.0
    private var busy = 0.0

    init() {
        _ = Self.openedAt
        UIDevice.current.isBatteryMonitoringEnabled = true
        NotificationCenter.default.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            guard raw == AVAudioSession.InterruptionType.ended.rawValue else { return }
            MainActor.assumeIsolated { self?.resume() }
        }
        if UserDefaults.standard.bool(forKey: "hasModels") { load() }
        if let name = UserDefaults.standard.string(forKey: "replay") {
            let seconds = UserDefaults.standard.double(forKey: "seconds")
            Task {
                do { try await replay(name, seconds: seconds) } catch { print("Replay failed: \(error)") }
            }
        }
    }

    func choose(_ code: String) {
        language = code
        UserDefaults.standard.set(code, forKey: "language")
        load()
    }

    /// Gets the models ready in the background. A recording can start before that is done.
    func load() {
        let before = loading
        let (language, separatesSpeakers) = (language, !isJustMe)
        let task = Task {
            _ = try? await before?.value
            return try await engine.load(language: language, separatesSpeakers: separatesSpeakers, directory: folderForModels) { step in
                Task { @MainActor in self.show(step) }
            }
        }
        loading = task
        models = .preparing
        // iOS stops an app when the screen turns off, and preparing the models can take longer than that.
        UIApplication.shared.isIdleTimerDisabled = true
        Task {
            defer { if loading == task { UIApplication.shared.isIdleTimerDisabled = false } }
            do {
                loadReport = try await task.value
                saveLoadTime()
                UserDefaults.standard.set(true, forKey: "hasModels")
                if loading == task { models = .ready }
            } catch {
                print("Couldn't load the models: \(error)")
                if loading == task { models = .failed(error.localizedDescription) }
            }
        }
    }

    /// Keeps how long after the app opened the models were ready.
    private func saveLoadTime() {
        struct Load: Codable {
            var readyAfter: Double
            var justMe: Bool
            var report: LoadReport
        }
        let load = Load(readyAfter: Date().timeIntervalSince(Self.openedAt), justMe: isJustMe, report: loadReport)
        print("Models ready:", load)
        try? JSONEncoder().encode(load).write(to: URL.documentsDirectory.appending(path: "load.json"))
    }

    private func show(_ step: LoadStep) {
        switch (step, models) {
        case (.downloading(let fraction), .preparing), (.downloading(let fraction), .downloading): models = .downloading(fraction)
        case (.preparing, .downloading): models = .preparing
        default: return
        }
    }

    /// Starts the microphone at once. The models catch up when they're ready.
    func start() async {
        // A second tap can come in before the first one has started the microphone.
        guard phase == .idle else { return }
        phase = .starting
        startedAt = .now
        problem = nil
        guard await AVAudioApplication.requestRecordPermission() else {
            problem = "Allow the microphone in Settings > Apps > Steno Test."
            phase = .idle
            return
        }
        do {
            try prepare(folderNamed: startedAt.formatted(.iso8601).replacingOccurrences(of: ":", with: "-"))
            try AVAudioSession.sharedInstance().setCategory(.record, mode: .default)
            try AVAudioSession.sharedInstance().setActive(true)
            let (pieces, continuation) = AsyncStream.makeStream(of: Piece.self)
            input = continuation
            try Microphone.start(audio, writingTo: folder.appending(path: "audio.caf"), rate: Self.rate) {
                continuation.yield(Piece(samples: $0, at: .now))
            }
            phase = .recording
            hearing = Task { await hear(pieces) }
        } catch {
            input = nil
            problem = error.localizedDescription
            phase = .idle
        }
    }

    private func prepare(folderNamed name: String) throws {
        (transcript, result, samples) = (Transcript(), nil, [])
        (captured, heard, busy, lag) = (0, 0, 0, 0)
        cleaning?.stop()
        cleaning = Cleaning(lists: lists, isJustMe: isJustMe)
        startBattery = UIDevice.current.batteryLevel
        folder = URL.documentsDirectory.appending(path: name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    /// Plays an earlier recording through everything after the microphone, as fast as it was recorded. It's for tests from
    /// the Mac: open the app with `-replay <folder> -seconds <number>`.
    private func replay(_ name: String, seconds: Double) async throws {
        let file = try AVAudioFile(forReading: URL.documentsDirectory.appending(path: name).appending(path: "audio.caf"))
        let count = min(AVAudioFrameCount(file.length), AVAudioFrameCount(seconds * Self.rate))
        guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: count) else { return }
        try file.read(into: buffer, frameCount: count)
        guard let channel = buffer.floatChannelData?[0] else { return }
        let all = Array(UnsafeBufferPointer(start: channel, count: Int(buffer.frameLength)))

        startedAt = .now
        try prepare(folderNamed: "replay")
        phase = .recording
        UIApplication.shared.isIdleTimerDisabled = true
        let (pieces, continuation) = AsyncStream.makeStream(of: Piece.self)
        input = continuation
        hearing = Task { await hear(pieces) }
        let piece = Int(Self.rate / 10)
        for (index, start) in stride(from: 0, to: all.count, by: piece).enumerated() {
            let due = startedAt.addingTimeInterval(Double(index + 1) / 10)
            try await Task.sleep(for: .seconds(max(0, due.timeIntervalSinceNow)))
            continuation.yield(Piece(samples: Array(all[start..<min(start + piece, all.count)]), at: .now))
        }
        await stop()
        await cleaning?.finish()
        UIApplication.shared.isIdleTimerDisabled = false
        print("Replay done")
    }

    /// Goes on after a phone call or Siri.
    private func resume() {
        guard phase == .recording else { return }
        try? AVAudioSession.sharedInstance().setActive(true)
        try? audio.start()
    }

    private func hear(_ pieces: AsyncStream<Piece>) async {
        var outcome = Result()
        var lastSample = -Self.secondsBetweenSamples
        await engine.begin(onePerson: isJustMe)
        if loading == nil { load() }
        do {
            _ = try await loading?.value
            outcome.modelsAfter = Date().timeIntervalSince(startedAt)
        } catch {
            outcome.error = "\(error) while loading"
        }
        for await piece in pieces {
            if outcome.firstAudioAfter == nil { outcome.firstAudioAfter = piece.at.timeIntervalSince(startedAt) }
            captured += Double(piece.samples.count) / Self.rate
            // The audio is still being saved, so the recording goes on without the models.
            guard outcome.error == nil else { continue }
            let state = Self.phoneState
            let before = transcript.wordCount
            let started = Date()
            do {
                transcript = try await engine.hear(piece.samples)
                cleaning?.update(transcript)
            } catch {
                outcome.error = "\(error) after \(Int(heard)) s, \(state)"
                continue
            }
            busy += Date().timeIntervalSince(started)
            heard += Double(piece.samples.count) / Self.rate
            lag = Date().timeIntervalSince(piece.at)
            if outcome.caughtUpAfter != nil {
                outcome.mostBehind = max(outcome.mostBehind, lag)
            } else if lag < Self.live {
                outcome.caughtUpAfter = Date().timeIntervalSince(startedAt)
            }
            if state == "locked" { outcome.wordsWhileLocked += transcript.wordCount - before }
            if heard - lastSample >= Self.secondsBetweenSamples {
                lastSample = heard
                samples.append(sample(state))
                save(outcome)
            }
        }
        if outcome.error == nil {
            do { transcript = try await engine.finish() } catch { outcome.error = "\(error) at the end" }
        }
        cleaning?.update(transcript, isFinished: true)
        save(outcome)
        if let cleaning { Task { await saveCleaned(cleaning, transcript, in: folder) } }
    }

    func stop() async {
        phase = .finishing
        // Without the microphone iOS soon stops an app that isn't open, and the last words may still have to come.
        let more = UIApplication.shared.beginBackgroundTask()
        defer { UIApplication.shared.endBackgroundTask(more) }
        if audio.isRunning {
            audio.inputNode.removeTap(onBus: 0)
            audio.stop()
        }
        input?.finish()
        await hearing?.value
        (input, hearing) = (nil, nil)
        try? AVAudioSession.sharedInstance().setActive(false)
        phase = .idle
    }

    private func saveCleaned(_ cleaning: Cleaning, _ transcript: Transcript, in folder: URL) async {
        struct Cleaned: Codable {
            var report: Cleaning.Report
            var lines: [Line]
        }
        await cleaning.finish()
        let lines = transcript.lines.map { line in
            Line(id: line.id, speaker: line.speaker, start: line.start, end: line.end, text: cleaning.text(of: line))
        }
        try? JSONEncoder().encode(Cleaned(report: cleaning.report, lines: lines)).write(to: folder.appending(path: "cleaned.json"))
    }

    private func sample(_ state: String) -> Sample {
        Sample(
            at: Date().timeIntervalSince(startedAt), state: state, heard: heard, busy: busy, words: transcript.wordCount,
            memoryMB: Self.memoryMB, battery: UIDevice.current.batteryLevel, heat: ProcessInfo.processInfo.thermalState.rawValue)
    }

    private func save(_ outcome: Result) {
        var outcome = outcome
        outcome.seconds = Date().timeIntervalSince(startedAt)
        outcome.words = transcript.wordCount
        outcome.batteryUsed = max(0, startBattery - UIDevice.current.batteryLevel)
        result = outcome
        let report = Report(
            device: Self.model, system: UIDevice.current.systemVersion, language: language, justMe: isJustMe, load: loadReport, result: outcome, samples: samples)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        do {
            try encoder.encode(report).write(to: folder.appending(path: "report.json"))
            try encoder.encode(transcript).write(to: folder.appending(path: "transcript.json"))
        } catch {
            print("Couldn't save the results: \(error)")
        }
    }

    /// "locked" starts about ten seconds after the screen goes off, when iOS closes the protected files.
    private static var phoneState: String {
        if !UIApplication.shared.isProtectedDataAvailable { return "locked" }
        return UIApplication.shared.applicationState == .active ? "open" : "background"
    }

    private static var model: String {
        var info = utsname()
        uname(&info)
        return withUnsafeBytes(of: &info.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    }

    private static var memoryMB: Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let status = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return status == KERN_SUCCESS ? Double(info.phys_footprint) / 1e6 : 0
    }
}

/// The microphone, away from the main thread because audio arrives on its own.
private enum Microphone {
    static func start(_ engine: AVAudioEngine, writingTo url: URL, rate: Double, deliver: @escaping @Sendable ([Float]) -> Void) throws {
        let source = engine.inputNode.outputFormat(forBus: 0)
        guard let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false),
            let converter = AVAudioConverter(from: source, to: target)
        else { throw CocoaError(.featureUnsupported) }
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate, AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16,
        ]
        let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        engine.inputNode.installTap(onBus: 0, bufferSize: 4_800, format: source) { buffer, _ in
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * rate / source.sampleRate) + 16
            guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
            var given = false
            converter.convert(to: output, error: nil) { _, status in
                status.pointee = given ? .noDataNow : .haveData
                given = true
                return buffer
            }
            guard output.frameLength > 0, let channel = output.floatChannelData?[0] else { return }
            try? file.write(from: output)
            deliver(Array(UnsafeBufferPointer(start: channel, count: Int(output.frameLength))))
        }
        engine.prepare()
        try engine.start()
    }
}
