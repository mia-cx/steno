import Foundation
import StenoKit
import Testing

/// The system refuses everything that this process writes to a file until there is room again.
private func disk(isFull: Bool) {
    signal(SIGXFSZ, SIG_IGN)
    var limit = rlimit()
    getrlimit(RLIMIT_FSIZE, &limit)
    limit.rlim_cur = isFull ? 0 : limit.rlim_max
    setrlimit(RLIMIT_FSIZE, &limit)
}

/// Proves that the app gets over a full disk at every moment that it saves something, by itself, and that nothing that was
/// said is missing after it. In a process of its own, because the disk is full for all of it. The bridge's own test,
/// `crates/steno-phone/tests/full_disk.rs`, fails every single write in turn.
@Test func aFullDiskLosesNothing() async {
    await #expect(processExitsWith: .success) {
        for moment in Moment.allCases { try await record(whenFullAt: moment) }
    }
}

/// Proves that a Memo that is deleted before its last sound could be written doesn't hold up the next one.
@Test func aDeletedMemoHoldsNothingUp() async {
    await #expect(processExitsWith: .success) { try await deleteAfterAFailedStop() }
}

@MainActor private func deleteAfterAFailedStop() async throws {
    let world = World(MadeUpSpeech(Room(words: [(" one", 0.5, 0.9)])))
    // Long enough to delete it in between.
    world.retry = .seconds(1)
    let desk = try await world.start()
    try await desk.startMemo(id: "a1", to: .otherApp)
    world.microphone.hear(0, 1.5)
    try await Task.sleep(for: .milliseconds(200))
    disk(isFull: true)
    await desk.stop()
    disk(isFull: false)
    precondition(desk.problem != nil, "the stop failed")
    await desk.delete(try #require(desk.entries.first))

    try await desk.startMemo(id: "a2", to: .otherApp)
    world.microphone.hear(0, 1.5)
    await desk.stop()
    await eventually("the next Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.map(\.id) == ["a2"] && desk.memos.first?.raw == "one")
}

private enum Moment: CaseIterable {
    case start, sound, phoneCall, stop, words, cleaning, delivery
}

@MainActor private func record(whenFullAt full: Moment) async throws {
    let room = Room(
        words: [(" one", 0.5, 0.9), (" two", 1.2, 1.6), (" three", 25.1, 25.4), (" four", 26.2, 26.5)],
        talking: [(0, 0.4, 1.8), (0, 25, 26.8)])
    let isMemo = full != .words
    let world = World(MadeUpSpeech(room, isLoaded: full != .words))
    world.cleaner.isHeldBack = true
    world.phone.isOpen = false
    let desk = try await world.start(waits: full != .words)

    /// Fills the disk, does something, waits until the app notices, and makes room.
    func fill(during work: () async throws -> Void) async rethrows {
        disk(isFull: true)
        defer { disk(isFull: false) }
        desk.problem = nil
        try await work()
        for _ in 0..<1_000 where desk.problem == nil { try? await Task.sleep(for: .milliseconds(10)) }
        precondition(desk.problem != nil, "\(full): nothing failed")
    }
    func start() async throws {
        if isMemo { try await desk.startMemo(id: "a1", to: .newNote) } else { try await desk.startCall() }
    }

    if full == .start { await fill { try? await start() } }
    try await start()
    precondition(desk.isRecording, "\(full): the second try records")
    if full == .sound {
        await fill { world.microphone.hear(0, 3) }
    } else {
        world.microphone.hear(0, 3)
    }
    world.microphone.sounds?.yield(.paused)
    if full == .phoneCall {
        await fill { world.microphone.sounds?.yield(.resumed(after: 22)) }
    } else {
        world.microphone.sounds?.yield(.resumed(after: 22))
    }
    world.microphone.hear(25, 27.3)
    if full == .stop { await fill { await desk.stop() } } else { await desk.stop() }
    if full == .words { await fill { await world.speech.finishLoading() } }

    let session = try #require(desk.session)
    await eventually("\(full): everything is heard") { session.isHeard && world.cleaner.asked > 0 }
    if full == .cleaning {
        await fill { world.cleaner.isHeldBack = false }
    } else {
        world.cleaner.isHeldBack = false
    }
    await eventually("\(full): everything is clean") { session.isFinished }
    #expect(session.lines.map(\.raw).joined(separator: " ") == "one two three four", "\(full)")
    #expect(session.lines.allSatisfy { $0.cleaned.first?.isUppercase == true }, "\(full)")

    guard isMemo else {
        let id = try #require(session.recording.callId())
        #expect(try desk.steno.callLines(call: id) == session.lines, "\(full)")
        #expect(session.lines.map(\.start) == [0.5, 25.1], "\(full)")
        return
    }
    #expect(desk.memos.map(\.cleaned) == ["One two three four."], "\(full)")
    #expect(await desk.textOfLastMemo() == "One two three four.", "\(full)")
    world.phone.isOpen = true
    if full == .delivery {
        await fill { await desk.opened() }
        #expect(world.phone.opened.isEmpty, "Obsidian's answer would not count")
    }
    await desk.opened()
    #expect(world.phone.opened.count == 1 && desk.memos.map(\.delivery) == [.sent], "\(full)")
}
