import AVFoundation
import CoreML
@preconcurrency import FluidAudio
import StenoKit

/// Nemotron Labs Unified for words, Nemotron 3 Diarization for Speakers and Silero for whether anybody talks. They run on
/// the Neural Engine, because iOS keeps an app that isn't open away from the graphics chip.
public actor CoreMLModels: SpeechModels {
    private static let speakersPreset = "fast32-split-w8a8"

    private let folder: URL
    private let words = Shared<StreamingUnifiedAsrManager>()
    private let speakers = Shared<Nemotron3Diarizer>()
    private let voice = Shared<VadManager>()
    private var voiceState = VadStreamState.initial()
    /// How many samples the words model has heard since it started afresh.
    private var heard = 0

    /// Downloads go to this folder too.
    public init(folder: URL) { self.folder = folder }

    /// The mark is there once all of them loaded, because a download can stop halfway.
    private var mark: URL { folder.appending(path: "complete") }
    public var isDownloaded: Bool { FileManager.default.fileExists(atPath: mark.path) }

    public func load(tellsSpeakersApart: Bool, step: @escaping @Sendable (LoadStep) -> Void) async throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // They can be downloaded again, so they don't belong in a backup.
        var folder = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try folder.setResourceValues(values)

        let progress: ProgressHandler = { update in
            step(update.fractionCompleted < 1 ? .downloading(update.fractionCompleted) : .preparing)
        }
        try await words.load {
            do {
                return try await loadWords(.int8, progress)
            } catch let error as URLError {
                throw error
            } catch {
                // Some iPhone chips can't run the small version, see FluidAudio issue 828.
                return try await loadWords(.fp16, progress)
            }
        }
        try await voice.load {
            try await VadManager(
                config: VadConfig(computeUnits: .cpuAndNeuralEngine), modelDirectory: self.folder, progressHandler: progress)
        }
        if tellsSpeakersApart || !isDownloaded {
            try await speakers.load {
                guard let preset = Nemotron3Config.preset(named: Self.speakersPreset) else {
                    throw CocoaError(.featureUnsupported)
                }
                let models = try await Nemotron3Models.loadFromHuggingFace(
                    config: preset, cacheDirectory: self.folder, computeUnits: .cpuAndNeuralEngine, progressHandler: progress)
                return Nemotron3Diarizer(config: preset, models: models)
            }
        }
        try Data().write(to: mark)
    }

    private func loadWords(
        _ precision: UnifiedEncoderPrecision, _ progress: @escaping ProgressHandler
    ) async throws -> StreamingUnifiedAsrManager {
        let configuration = MLModelConfiguration()
        configuration.computeUnits = .cpuAndNeuralEngine
        let manager = StreamingUnifiedAsrManager(
            configuration: configuration, config: UnifiedConfig(family: .nemotronMultilingual(.auto)), encoderPrecision: precision)
        try await manager.loadModels(to: folder, progressHandler: progress)
        return manager
    }

    public func unload() async {
        await words.unload()
        await voice.unload()
        await speakers.unload()
    }

    public func hearWords(_ samples: [Float], isFirst: Bool, isLast: Bool) async throws -> (tokens: [Token], until: UInt64) {
        guard let words = words.model else { throw CocoaError(.featureUnsupported) }
        if isFirst {
            try await words.reset()
            heard = 0
        }
        heard += samples.count
        if !samples.isEmpty { try await words.appendAudio(Self.buffer(samples)) }
        if isLast { _ = try await words.finish() } else { try await words.processBufferedAudio() }
        let tokens = await words.consumeTokenTimings().map { token in
            Token(text: token.token, start: Self.moment(token.startTime), end: Self.moment(token.endTime))
        }
        // It works in whole chunks, and wants to hear a bit more after each.
        let config = await words.config
        let (chunk, after) = (config.chunkSamples, config.rightSamples)
        return (tokens, UInt64(isLast ? heard : max(0, heard - after) / chunk * chunk))
    }

    public func hearSpeakers(_ samples: [Float], isFirst: Bool, isLast: Bool) throws -> [Float] {
        guard let speakers = speakers.model else { throw CocoaError(.featureUnsupported) }
        if isFirst { speakers.reset() }
        speakers.appendAudio(samples)
        return try (speakers.processBufferedAudio() + (isLast ? speakers.finishStream() : [])).flatMap(\.probabilities)
    }

    public func hearVoice(_ samples: [Float], isFirst: Bool) async throws -> [Float] {
        guard let voice = voice.model else { throw CocoaError(.featureUnsupported) }
        if isFirst { voiceState = .initial() }
        var chances: [Float] = []
        for start in stride(from: 0, to: samples.count, by: VadManager.chunkSize) {
            let heard = try await voice.processStreamingChunk(
                Array(samples[start..<start + VadManager.chunkSize]), state: voiceState)
            voiceState = heard.state
            chances.append(heard.probability)
        }
        return chances
    }

    private static func moment(_ seconds: Double) -> UInt64 { UInt64(max(0, seconds) * 16_000) }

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
