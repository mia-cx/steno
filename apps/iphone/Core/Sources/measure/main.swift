// Plays a WAV file (16 kHz, mono) through the app's own code as a Call, and prints who said what as JSON.
// usage: measure <file.wav> <folder with the models>
import AVFoundation
import Speech
import StenoKit

final class Keys: KeyStore, @unchecked Sendable {
    private var key = Data()
    func read(name: String) throws(KeyError) -> Data { key }
    func write(name: String, key: Data) throws(KeyError) { self.key = key }
}

struct Transcript: Encodable {
    struct Line: Encodable {
        var speaker: UInt32
        var start: Double
        var text: String
    }
    var lines: [Line]
}

let file = try AVAudioFile(forReading: URL(fileURLWithPath: CommandLine.arguments[1]))
precondition(file.processingFormat.sampleRate == 16_000 && file.processingFormat.channelCount == 1)
let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length))!
try file.read(into: buffer)
let samples = Array(UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))

let folder = URL.temporaryDirectory.appending(path: "steno-measure-\(UUID().uuidString)")
defer { try? FileManager.default.removeItem(at: folder) }
let steno = try Steno.open(folder: folder.path, keys: Keys())
let call = try steno.startCall()
let models = CoreMLModels(folder: URL(fileURLWithPath: CommandLine.arguments[2]))
try await models.load(tellsSpeakersApart: true) { _ in }

let started = Date()
_ = try call.startHearing()
// As it comes from the microphone: every step sees one more second.
for start in stride(from: 0, to: samples.count, by: 16_000) {
    try call.append(samples: Array(samples[start..<min(start + 16_000, samples.count)]))
    try await hear()
}
try call.stop()
try await hear()
let seconds = Date().timeIntervalSince(started)

func hear() async throws {
    while true {
        switch try call.nextStep() {
        case .words(let samples, let isFirst, let isLast):
            let heard = try await models.hearWords(samples, isFirst: isFirst, isLast: isLast)
            _ = try call.hearWords(tokens: heard.tokens, until: heard.until)
        case .speakers(let samples, let isFirst, let isLast):
            _ = try call.hearSpeakers(levels: try await models.hearSpeakers(samples, isFirst: isFirst, isLast: isLast))
        case .voice(let samples, let isFirst):
            call.hearVoice(chances: try await models.hearVoice(samples, isFirst: isFirst))
        case .wait, .done: return
        }
    }
}

let lines = try steno.callLines(call: call.callId()!).map { Transcript.Line(speaker: $0.speaker, start: $0.start, text: $0.raw) }
print(String(decoding: try JSONEncoder().encode(Transcript(lines: lines)), as: UTF8.self))
FileHandle.standardError.write(Data("\(Double(samples.count) / 16_000 / seconds) times real time\n".utf8))
