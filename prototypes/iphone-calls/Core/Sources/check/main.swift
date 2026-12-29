// Plays a WAV file (16 kHz, mono) through the engine in small pieces, as a microphone would, and prints the result.
// usage: check <file.wav> <language> <folder for the models> [seconds of silence before a fresh start, 0 for never]
import AVFoundation
import CallCore

let arguments = CommandLine.arguments
let file = try AVAudioFile(forReading: URL(fileURLWithPath: arguments[1]))
precondition(file.processingFormat.sampleRate == 16_000 && file.processingFormat.channelCount == 1)
let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length))!
try file.read(into: buffer)
let samples = Array(UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))

let pause = arguments.count > 4 ? Double(arguments[4])! : 0
let engine = CallEngine()
await engine.restart(afterSilence: pause > 0 ? pause : nil)
let report = try await engine.load(language: arguments[2], directory: URL(fileURLWithPath: arguments[3])) { _ in }
let started = Date()
let piece = 1_600
for start in stride(from: 0, to: samples.count, by: piece) {
    _ = try await engine.hear(Array(samples[start..<min(start + piece, samples.count)]))
}
let transcript = try await engine.finish()
let seconds = Date().timeIntervalSince(started)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
print(String(decoding: try encoder.encode(transcript), as: UTF8.self))
FileHandle.standardError.write(Data("loaded in \(report), \(Double(samples.count) / 16_000 / seconds) times real time\n".utf8))
