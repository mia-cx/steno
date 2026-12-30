import AVFoundation
import StenoKit
import UIKit

/// The iPhone's microphone. A phone call takes it away, and other headphones change its format. Both need a new start.
@MainActor
final class PhoneMicrophone: Microphone {
    private var engine = AVAudioEngine()
    private var sounds: AsyncStream<Sound>.Continuation?
    private var pausedAt: ContinuousClock.Instant?
    private var watching: [Task<Void, Never>] = []

    nonisolated init() {}

    func start() async throws -> AsyncStream<Sound> {
        guard await isAllowed() else { throw MicrophoneNotAllowed() }
        let (stream, sounds) = AsyncStream.makeStream(of: Sound.self)
        self.sounds = sounds
        do {
            try listen()
        } catch {
            stop()
            throw error
        }
        watch()
        return stream
    }

    func stop() {
        watching.forEach { $0.cancel() }
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        sounds?.finish()
        (watching, sounds, pausedAt) = ([], nil, nil)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// iOS can only ask while the app is open.
    private func isAllowed() async -> Bool {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: true
        case .undetermined where UIApplication.shared.applicationState != .background:
            await AVAudioApplication.requestRecordPermission()
        default: false
        }
    }

    private func listen() throws {
        guard let sounds else { return }
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .default)
        try session.setActive(true)
        // A new one, because the old one keeps the format of a microphone that can be gone.
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        engine = AVAudioEngine()
        try Self.tap(engine, sounds)
        engine.prepare()
        try engine.start()
    }

    /// Outside the main thread's code, because sound arrives on a thread of its own.
    private nonisolated static func tap(_ engine: AVAudioEngine, _ sounds: AsyncStream<Sound>.Continuation) throws {
        let source = engine.inputNode.outputFormat(forBus: 0)
        guard source.sampleRate > 0,
            let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false),
            let converter = AVAudioConverter(from: source, to: target)
        else { throw CocoaError(.featureUnsupported) }
        engine.inputNode.installTap(onBus: 0, bufferSize: 4_800, format: source) { buffer, _ in
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * target.sampleRate / source.sampleRate) + 16
            guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
            nonisolated(unsafe) var next: AVAudioPCMBuffer? = buffer
            converter.convert(to: output, error: nil) { _, status in
                defer { next = nil }
                status.pointee = next == nil ? .noDataNow : .haveData
                return next
            }
            guard output.frameLength > 0, let channel = output.floatChannelData?[0] else { return }
            sounds.yield(.samples(Array(UnsafeBufferPointer(start: channel, count: Int(output.frameLength)))))
        }
    }

    private func watch() {
        let center = NotificationCenter.default
        func on(_ name: Notification.Name, _ act: @escaping @MainActor (AVAudioSession.InterruptionType?) -> Void) {
            watching.append(
                Task {
                    let notes = center.notifications(named: name).map { note in
                        (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init)
                    }
                    for await type in notes { act(type) }
                })
        }
        on(AVAudioSession.interruptionNotification) { [weak self] type in
            if type == .began { self?.pause() } else { self?.resume() }
        }
        // iOS doesn't always tell when a phone call is over, or doesn't let a closed app have the microphone back yet.
        on(UIApplication.didBecomeActiveNotification) { [weak self] _ in
            if self?.pausedAt != nil { self?.resume() }
        }
        on(.AVAudioEngineConfigurationChange) { [weak self] _ in
            guard let self, pausedAt == nil, !engine.isRunning else { return }
            pause()
            resume()
        }
        // Everything that made sound is gone, so this recording is over.
        on(AVAudioSession.mediaServicesWereResetNotification) { [weak self] _ in self?.sounds?.finish() }
    }

    private func pause() {
        guard pausedAt == nil else { return }
        pausedAt = .now
        sounds?.yield(.paused)
    }

    private func resume() {
        guard let pausedAt, (try? listen()) != nil else { return }
        let seconds = pausedAt.duration(to: .now) / .seconds(1)
        self.pausedAt = nil
        sounds?.yield(.resumed(after: seconds))
    }
}
