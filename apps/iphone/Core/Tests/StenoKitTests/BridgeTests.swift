import Foundation
import StenoKit
import Testing

/// Proves that Swift gets the same turns from the shared core as `steno-core`'s own test for turns, from the same words and
/// voices.
@Test @MainActor func swiftGetsTheTurnsThatRustMakes() async throws {
    let room = Room(
        words: [
            (" Shall", 0.6, 0.9), (" we", 0.9, 1.2), (" pa", 1.2, 1.5), ("int", 1.5, 1.7), (" it?", 2.05, 2.2),
            (" Blue", 2.3, 2.6), (",", 2.6, 2.7), (" please.", 2.7, 3.05), (" Fine", 5.0, 5.3), (" by", 6.2, 6.4),
            (" me", 6.4, 6.6), (".", 7.4, 7.5), (" So", 10.0, 12.1), (" that", 12.1, 12.3), (" is", 13.7, 13.9),
            (".", 16.0, 16.1), ("Good.", 18.5, 18.8),
        ],
        talking: [(0, 0.5, 2.0), (1, 2.0, 3.5), (2, 6.0, 7.0)])
    let world = World(MadeUpSpeech(room))
    world.cleaner.isAvailable = false
    let desk = try await world.start()
    try await desk.startCall()
    for second in 0..<20 { world.microphone.hear(Double(second), Double(second + 1)) }
    await desk.stop()
    await eventually("the Call is finished") { desk.session?.isFinished == true }

    let expected: [(UInt32, Double, String)] = [
        (0, 0.6, "Shall we paint it?"), (1, 2.3, "Blue, please."), (2, 5.0, "Fine by me."), (2, 10.0, "So"),
        (2, 12.1, "that is"), (2, 18.5, "Good."),
    ]
    let lines = try #require(desk.session?.lines)
    #expect(lines.map(\.speaker) == expected.map(\.0))
    #expect(lines.map(\.start) == expected.map(\.1))
    #expect(lines.map(\.raw) == expected.map(\.2))
    let id = try #require(desk.session?.recording.callId())
    #expect(try desk.steno.callLines(call: id) == lines)
}
