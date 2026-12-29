import AVFoundation
import CallCore
import Observation
import UIKit

/// Records a Call with the iPhone's microphone, sends it through the engine, and keeps what the test needs to know.
/// Every recording gets its own folder in Documents with the audio, the transcript and the measurements, so that a
/// recording is never lost when a model stops.
@MainActor @Observable
final class Recorder {
    enum Phase: Equatable {
        case needsModels, downloading(Double), preparing(since: Date), ready, starting, recording, finishing, failed(String)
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
        var mostBehind = 0.0
        var batteryUsed: Float = 0
        var error: String?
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
    private static let pause = 0.75

    private(set) var phase = Phase.needsModels
    private(set) var transcript = Transcript()
    private(set) var result: Result?
    private(set) var startedAt = Date()
    private(set) var lag = 0.0
    private(set) var language = UserDefaults.standard.string(forKey: "language") ?? "auto"

    /// Whether one person talks, close to the phone.
    var isJustMe = UserDefaults.standard.bool(forKey: "justMe") {
        didSet { UserDefaults.standard.set(isJustMe, forKey: "justMe") }
    }

    private let engine = CallEngine()
    private let audio = AVAudioEngine()
    private let models = URL.applicationSupportDirectory.appending(path: "Models")
    private var loadReport = LoadReport()
    private var samples: [Sample] = []
    private var folder = URL.documentsDirectory
    private var input: AsyncStream<[Float]>.Continuation?
    private var hearing: Task<Void, Never>?
    private var startBattery: Float = 0
    private var captured = 0.0
    private var heard = 0.0
    private var busy = 0.0

    init() {
        UIDevice.current.isBatteryMonitoringEnabled = true
        NotificationCenter.default.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            guard raw == AVAudioSession.InterruptionType.ended.rawValue else { return }
            MainActor.assumeIsolated { self?.resume() }
        }
        if UserDefaults.standard.bool(forKey: "hasModels") { Task { await load() } }
    }

    func choose(_ code: String) {
        language = code
        UserDefaults.standard.set(code, forKey: "language")
        Task { await load() }
    }

    func load() async {
        phase = .preparing(since: .now)
        UIApplication.shared.isIdleTimerDisabled = true
        defer { UIApplication.shared.isIdleTimerDisabled = false }
        do {
            loadReport = try await engine.load(language: language, directory: models) { step in
                Task { @MainActor in self.show(step) }
            }
            UserDefaults.standard.set(true, forKey: "hasModels")
            phase = .ready
        } catch {
            phase = .failed(error.localizedDescription)
        }
    }

    private func show(_ step: LoadStep) {
        switch (step, phase) {
        case (_, .ready), (_, .failed), (.preparing, .preparing): return
        case (.downloading(let fraction), _): phase = .downloading(fraction)
        case (.preparing, _): phase = .preparing(since: .now)
        }
    }

    func start() async {
        // A second tap can come in before the first one has started the microphone.
        guard phase == .ready else { return }
        phase = .starting
        guard await AVAudioApplication.requestRecordPermission() else {
            phase = .failed("Allow the microphone in Settings > Apps > Steno Test.")
            return
        }
        do {
            (transcript, result, samples) = (Transcript(), nil, [])
            (captured, heard, busy, lag) = (0, 0, 0, 0)
            startedAt = .now
            startBattery = UIDevice.current.batteryLevel
            folder = URL.documentsDirectory.appending(path: startedAt.formatted(.iso8601).replacingOccurrences(of: ":", with: "-"))
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try AVAudioSession.sharedInstance().setCategory(.record, mode: .default)
            try AVAudioSession.sharedInstance().setActive(true)
            await engine.restart(afterSilence: isJustMe ? Self.pause : nil)
            let (pieces, continuation) = AsyncStream.makeStream(of: [Float].self)
            input = continuation
            try Microphone.start(audio, writingTo: folder.appending(path: "audio.caf"), rate: Self.rate) { continuation.yield($0) }
            phase = .recording
            hearing = Task { await hear(pieces) }
        } catch {
            input = nil
            phase = .failed(error.localizedDescription)
        }
    }

    /// Goes on after a phone call or Siri.
    private func resume() {
        guard phase == .recording else { return }
        try? AVAudioSession.sharedInstance().setActive(true)
        try? audio.start()
    }

    private func hear(_ pieces: AsyncStream<[Float]>) async {
        var outcome = Result()
        var lastSample = -Self.secondsBetweenSamples
        for await piece in pieces {
            captured += Double(piece.count) / Self.rate
            guard outcome.error == nil else { continue }
            let state = Self.phoneState
            let before = transcript.wordCount
            let started = Date()
            do {
                transcript = try await engine.hear(piece)
            } catch {
                // The audio is still being saved, so the recording goes on without the models.
                outcome.error = "\(error) after \(Int(heard)) s, \(state)"
                continue
            }
            busy += Date().timeIntervalSince(started)
            heard += Double(piece.count) / Self.rate
            lag = max(0, Date().timeIntervalSince(startedAt) - heard)
            outcome.mostBehind = max(outcome.mostBehind, lag)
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
        save(outcome)
    }

    func stop() async {
        phase = .finishing
        audio.inputNode.removeTap(onBus: 0)
        audio.stop()
        input?.finish()
        await hearing?.value
        (input, hearing) = (nil, nil)
        try? AVAudioSession.sharedInstance().setActive(false)
        phase = .ready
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
