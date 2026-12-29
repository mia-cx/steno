import AVFoundation
import CoreML
import FluidAudio

/// One turn: what one Speaker said until somebody else spoke.
public struct Line: Codable, Identifiable, Sendable {
    public let id: Int
    /// Speakers count from 0 in the order they were first heard.
    public let speaker: Int
    public let start: Double
    public var end: Double
    public var text: String
}

public struct Transcript: Codable, Sendable {
    public var lines: [Line] = []
    /// Words that are heard already, but whose Speaker isn't known yet.
    public var pending = ""
    public var wordCount = 0

    public init() {}
}

public enum LoadStep: Sendable {
    case downloading(Double)
    case preparing
}

/// How the models loaded, for the test results.
public struct LoadReport: Codable, Sendable {
    public var wordsSeconds = 0.0
    public var speakersSeconds = 0.0
    public var wordsPrecision = ""

    public init() {}
}

/// Turns 16 kHz mono audio into words with a Speaker, live and on the Neural Engine. Both models hear the same audio;
/// a word waits until the slower one, which tells Speakers apart, has heard that moment too.
///
/// For one person it can start the words model afresh after every pause. Without that, the model loses the first words
/// when the language changes and sticks the rest to the sentence before. With people further away it loses more words
/// than it saves, see the README.
public actor CallEngine {
    private struct Word {
        var text: String
        var start: Double
        var end: Double
    }

    private static let speakerCount = 8
    private static let framesPerSecond = 100.0
    /// A word ends where the next one starts, also after a silence, so a longer one says nothing about who spoke.
    private static let longestWord = 0.6
    /// How far around a word to look for a voice when nobody seems to speak during it.
    private static let search = 1.5
    private static let voice: Float = 0.3
    private static let rate = 16_000.0
    private static let quiet: Float = 0.35

    /// Seconds without a voice after which the words model starts afresh, or nil to never do that.
    private var pause: Double?

    private var words: StreamingUnifiedAsrManager?
    private var speakers: Nemotron3Diarizer?
    private var voices: VadManager?
    private var voiceState = VadStreamState.initial()
    /// Audio that is still too short for the model that hears whether anybody speaks.
    private var unchecked: [Float] = []
    private var silence = 0.0
    private var hasSpoken = false
    /// Seconds of audio in total, and when the words model last started afresh.
    private var heard = 0.0
    private var restartedAt = 0.0
    /// How sure the model is that each Speaker talks, for every 10 ms.
    private var activity: [Float] = []
    private var openWord: Word?
    private var waiting: [Word] = []
    private var transcript = Transcript()

    public init() {}

    /// Set this before a recording starts.
    public func restart(afterSilence seconds: Double?) { pause = seconds }

    /// Downloads the models when they aren't in `directory` yet, and loads them. The first load on a device takes long,
    /// because the system then prepares them for its Neural Engine.
    public func load(language: String, directory: URL, step: @escaping @Sendable (LoadStep) -> Void) async throws -> LoadReport {
        var report = LoadReport()
        let configuration = MLModelConfiguration()
        configuration.computeUnits = .cpuAndNeuralEngine
        let progress: ProgressHandler = { update in
            step(update.fractionCompleted < 1 ? .downloading(update.fractionCompleted) : .preparing)
        }

        let config = UnifiedConfig(family: .nemotronMultilingual(NemotronUnifiedLanguage(rawValue: language) ?? .auto))
        var started = Date()
        do {
            words = try await loadWords(config, .int8, configuration, directory, progress)
            report.wordsPrecision = "int8"
        } catch let error as URLError {
            throw error
        } catch {
            // Some iPhone chips can't run the small version, see FluidAudio issue 828.
            words = try await loadWords(config, .fp16, configuration, directory, progress)
            report.wordsPrecision = "fp16"
        }
        report.wordsSeconds = Date().timeIntervalSince(started)

        started = Date()
        guard let preset = Nemotron3Config.preset(named: "fast32-split-w8a8") else { throw CocoaError(.featureUnsupported) }
        let models = try await Nemotron3Models.loadFromHuggingFace(
            config: preset, cacheDirectory: directory, computeUnits: .cpuAndNeuralEngine, progressHandler: progress)
        speakers = Nemotron3Diarizer(config: preset, models: models)
        report.speakersSeconds = Date().timeIntervalSince(started)
        voices = try await VadManager(config: VadConfig(computeUnits: .cpuAndNeuralEngine), modelDirectory: directory, progressHandler: progress)
        return report
    }

    private func loadWords(
        _ config: UnifiedConfig, _ precision: UnifiedEncoderPrecision, _ configuration: MLModelConfiguration,
        _ directory: URL, _ progress: @escaping ProgressHandler
    ) async throws -> StreamingUnifiedAsrManager {
        let manager = StreamingUnifiedAsrManager(configuration: configuration, config: config, encoderPrecision: precision)
        try await manager.loadModels(to: directory, progressHandler: progress)
        return manager
    }

    /// Hears more of the Call, and returns everything that is known so far.
    public func hear(_ samples: [Float]) async throws -> Transcript {
        guard let words, let speakers else { throw CocoaError(.featureUnsupported) }
        try await words.appendAudio(Self.buffer(samples))
        try await words.processBufferedAudio()
        collect(await words.consumeTokenTimings())
        heard += Double(samples.count) / Self.rate
        if try await isPause(after: samples) { try await restartWords() }
        speakers.appendAudio(samples)
        for chunk in try speakers.processBufferedAudio() { activity += chunk.probabilities }
        assign(final: false)
        return transcript
    }

    /// Handles the last seconds, and makes the engine ready for the next Call.
    public func finish() async throws -> Transcript {
        guard let speakers else { throw CocoaError(.featureUnsupported) }
        try await restartWords()
        for chunk in try speakers.finishStream() { activity += chunk.probabilities }
        assign(final: true)
        let result = transcript
        speakers.reset()
        (activity, waiting, transcript) = ([], [], Transcript())
        (voiceState, unchecked, silence, hasSpoken) = (.initial(), [], 0, false)
        (heard, restartedAt) = (0, 0)
        return result
    }

    /// Whether everybody has just been quiet for long enough, after somebody spoke.
    private func isPause(after samples: [Float]) async throws -> Bool {
        guard let pause, let voices else { return false }
        unchecked += samples
        while unchecked.count >= VadManager.chunkSize {
            let heard = try await voices.processStreamingChunk(Array(unchecked.prefix(VadManager.chunkSize)), state: voiceState)
            unchecked.removeFirst(VadManager.chunkSize)
            voiceState = heard.state
            silence = heard.probability < Self.quiet ? silence + Double(VadManager.chunkSize) / Self.rate : 0
            hasSpoken = hasSpoken || silence == 0
        }
        guard hasSpoken, silence >= pause else { return false }
        hasSpoken = false
        return true
    }

    /// Takes the last words out of the words model, and lets it forget everything before now.
    private func restartWords() async throws {
        guard let words else { return }
        _ = try await words.finish()
        collect(await words.consumeTokenTimings())
        if let word = openWord { waiting.append(word) }
        openWord = nil
        try await words.reset()
        restartedAt = heard
    }

    /// Joins the pieces of words. A word can be spread over two calls, so the last one stays open.
    private func collect(_ tokens: [TokenTiming]) {
        for token in tokens {
            let text = token.token.replacingOccurrences(of: "▁", with: " ")
            if text.hasPrefix(" ") || openWord == nil {
                if let word = openWord { waiting.append(word) }
                openWord = Word(text: text.trimmingCharacters(in: .whitespaces), start: restartedAt + token.startTime, end: restartedAt + token.endTime)
            } else {
                openWord?.text += text
                openWord?.end = restartedAt + token.endTime
            }
        }
    }

    private func assign(final: Bool) {
        let known = Double(activity.count / Self.speakerCount) / Self.framesPerSecond
        while let word = waiting.first, final || word.start + Self.longestWord <= known {
            waiting.removeFirst()
            guard !word.text.isEmpty else { continue }
            let speaker = speaker(of: word) ?? transcript.lines.last?.speaker ?? 0
            transcript.wordCount += 1
            if let last = transcript.lines.indices.last, transcript.lines[last].speaker == speaker {
                transcript.lines[last].text += " " + word.text
                transcript.lines[last].end = word.end
            } else {
                transcript.lines.append(
                    Line(id: transcript.lines.count, speaker: speaker, start: word.start, end: word.end, text: word.text))
            }
        }
        transcript.pending = (waiting + (final ? [] : [openWord].compactMap { $0 })).map(\.text).joined(separator: " ")
    }

    /// Who talks most during a word, or else the nearest voice around it.
    private func speaker(of word: Word) -> Int? {
        let end = min(word.end, word.start + Self.longestWord)
        var margin = 0.0
        while margin <= Self.search {
            if let found = loudest(from: word.start - margin, to: end + margin) { return found }
            margin += 0.25
        }
        return nil
    }

    private func loudest(from start: Double, to end: Double) -> Int? {
        let frames = activity.count / Self.speakerCount
        let first = max(0, Int(start * Self.framesPerSecond))
        let last = min(frames, max(first + 1, Int(end * Self.framesPerSecond)))
        guard first < last else { return nil }
        var totals = [Float](repeating: 0, count: Self.speakerCount)
        var peak: Float = 0
        for frame in first..<last {
            for speaker in 0..<Self.speakerCount {
                let value = activity[frame * Self.speakerCount + speaker]
                totals[speaker] += value
                peak = max(peak, value)
            }
        }
        guard peak > Self.voice else { return nil }
        return totals.indices.max { totals[$0] < totals[$1] }
    }

    private static func buffer(_ samples: [Float]) throws -> AVAudioPCMBuffer {
        guard let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false),
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
            let channel = buffer.floatChannelData?[0]
        else { throw CocoaError(.featureUnsupported) }
        buffer.frameLength = AVAudioFrameCount(samples.count)
        samples.withUnsafeBufferPointer { channel.update(from: $0.baseAddress!, count: samples.count) }
        return buffer
    }
}
