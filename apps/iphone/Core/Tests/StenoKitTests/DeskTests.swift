import Foundation
import StenoKit
import Testing

private let bread = Room(words: [(" buy", 1.0, 1.3), (" bread", 1.3, 1.8)])

@MainActor private func record(_ desk: Desk, _ world: World, id: String = "a1", to destination: Destination? = nil) async throws {
    try await desk.startMemo(id: id, to: destination)
    world.microphone.hear(0, 4)
    await desk.stop()
}

/// Proves that nothing said in the first minute is lost when loading takes that long, and that recording doesn't wait.
@Test @MainActor func aMinuteOfLoadingLosesNothing() async throws {
    let words = (0..<30).map { (text: " word\($0)", start: Double($0) * 2, end: Double($0) * 2 + 0.5) }
    let world = World(MadeUpSpeech(Room(words: words, talking: [(0, 0, 60)]), isLoaded: false))
    let desk = try await world.start(waits: false)
    try await desk.startCall()
    for second in 0..<62 { world.microphone.hear(Double(second), Double(second + 1)) }
    #expect(desk.isRecording)
    #expect(desk.models == .preparing)
    #expect(desk.session?.lines.isEmpty == true)
    await world.speech.finishLoading()
    await eventually("the text catches up") { desk.session?.lines.contains { $0.raw.contains("word28") } == true }
    await desk.stop()
    await eventually("the Call is finished") { desk.session?.isFinished == true }
    #expect(desk.session?.lines.map(\.raw).joined(separator: " ") == (0..<30).map { "word\($0)" }.joined(separator: " "))
}

/// Proves that the Action button works while iOS still starts the app for it.
@Test @MainActor func aButtonStartsAMemoBeforeTheAppIsReady() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try world.desk()
    try await record(desk, world, to: .otherApp)
    await desk.begin()
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.map(\.raw) == ["buy bread"])
}

/// Proves that a phone call leaves a gap as long as it took, and that both sides of it are kept.
@Test @MainActor func aPhoneCallInterrupts() async throws {
    let room = Room(
        words: [(" before", 5.0, 5.5), (" after", 71.0, 71.5)], talking: [(0, 4, 7), (1, 70.5, 73)])
    let world = World(MadeUpSpeech(room))
    let desk = try await world.start()
    try await desk.startCall()
    world.microphone.hear(0, 10)
    world.microphone.sounds?.yield(.paused)
    await eventually("the screen says that it's paused") { desk.session?.isPaused == true }
    world.microphone.sounds?.yield(.resumed(after: 60))
    await eventually("the Lock Screen says that it goes on") { world.phone.phases.last == .recording }
    world.microphone.hear(70, 80)
    await desk.stop()
    await eventually("the Call is finished") { desk.session?.isFinished == true }
    #expect(desk.session?.lines.map(\.start) == [5, 71])
    #expect(desk.session?.lines.map(\.speaker) == [0, 1])
    #expect(world.phone.phases == [.recording, .paused, .recording, .writing, nil])
}

/// Proves that a recording that iOS stops is finished as if the owner did, and that the owner hears about it.
@Test @MainActor func iOSCutsARecordingOff() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try await world.start()
    try await desk.startMemo(to: .otherApp)
    world.microphone.hear(0, 4)
    world.microphone.sounds?.finish()
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.problem == .cutOff)
    #expect(!desk.isRecording)
    #expect(desk.memos.first?.cleaned == "Buy bread.")
}

/// Proves that the next start finishes the text of a recording during which iOS ended the app.
@Test @MainActor func theNextStartFinishesTheText() async throws {
    let world = World(MadeUpSpeech(bread))
    do {
        let memo = try #require(try world.open().startMemo(id: "a1", destination: .otherApp))
        try memo.append(samples: sound(0, 4))
    }
    let desk = try await world.start()
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.map(\.raw) == ["buy bread"])
}

/// Proves that a model that fails is loaded again, and that no word is lost or comes twice.
@Test @MainActor func aModelThatFailsStartsAgain() async throws {
    let world = World(MadeUpSpeech(bread, failures: 2))
    let desk = try await world.start()
    try await desk.startMemo(to: .otherApp)
    for second in 0..<4 { world.microphone.hear(Double(second), Double(second + 1)) }
    await desk.stop()
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.first?.raw == "buy bread")
    #expect(desk.models == .ready)
}

/// Proves that a Memo only counts as delivered once Obsidian answers, and that it can be sent again until then.
@Test @MainActor func aMemoIsDeliveredWhenObsidianAnswers() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try await world.start()

    world.phone.hasObsidian = false
    try await record(desk, world)
    await eventually("Obsidian isn't there") { desk.problem == .noObsidian }
    #expect(desk.memos.map(\.delivery) == [.sent])

    // Now it is there, but the plugin doesn't answer.
    world.phone.hasObsidian = true
    await desk.send(try #require(desk.memos.first))
    #expect(desk.memos.map(\.delivery) == [.sent])

    world.phone.obsidian = { _ in
        // The answer comes twice, because the plugin repeats it for a repeated link.
        for _ in 0..<2 { await desk.open(.delivered(id: "a1")) }
    }
    await desk.send(try #require(desk.memos.first))
    #expect(desk.memos.map(\.delivery) == [.delivered])
    let link = "obsidian://steno?id=a1&to=new&text=Buy%20bread.&x-success=steno%3A%2F%2Fdelivered%3Fid%3Da1"
    #expect(world.phone.opened.map(\.absoluteString) == [link, link, link])
}

/// Proves that a Memo made while Steno isn't open waits, and goes to Obsidian once when it is opened.
@Test @MainActor func aMemoFromTheLockScreenWaitsForTheApp() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try await world.start()
    world.phone.isOpen = false
    try await record(desk, world, to: .dailyNote)
    await eventually("the Lock Screen asks to open Steno") { world.phone.phases.last == .waiting }
    #expect(world.phone.opened.isEmpty)
    world.phone.isOpen = true
    await desk.opened()
    await desk.opened()
    #expect(world.phone.opened.count == 1)
    #expect(world.phone.phases.last == .some(nil))
}

/// Proves that a Memo goes to Obsidian once when Steno is opened just as it finishes.
@Test @MainActor func aMemoFinishesWhileTheAppOpens() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try await world.start()
    try await record(desk, world)
    let opening = (0..<20).map { _ in Task { await desk.opened() } }
    await eventually("it is sent") { desk.memos.first?.delivery == .sent }
    for one in opening { await one.value }
    await desk.opened()
    #expect(world.phone.opened.count == 1)
}

/// Proves that the same link from Obsidian records once, and that the owner is back in Obsidian at the end.
@Test @MainActor func aRepeatedLinkRecordsOnce() async throws {
    let world = World(MadeUpSpeech(bread))
    world.permissions.allow(["c0ffee"])
    let desk = try await world.start()
    let link = try #require(URL(string: "steno://memo?id=mjr2k9zt-4fz1x8a2b7c&to=cursor&key=c0ffee").flatMap(Link.init))
    world.phone.obsidian = { url in
        if url.absoluteString.contains("x-success") { await desk.open(.delivered(id: "mjr2k9zt-4fz1x8a2b7c")) }
    }
    await desk.open(link)
    await desk.open(link)
    world.microphone.hear(0, 4)
    await desk.stop()
    await eventually("it is delivered") { desk.memos.first?.delivery == .delivered }
    await desk.open(link)
    #expect(!desk.isRecording)
    #expect(desk.memos.count == 1)
    await eventually("Obsidian is back") { world.phone.opened.last?.absoluteString == "obsidian://" }
    #expect(world.phone.opened.count == 2)
}

/// Proves that no link records before the owner allows it, that one answer is enough for a vault, and that it can be taken
/// back.
@Test @MainActor func aLinkRecordsOnlyWithAnAllowedKey() async throws {
    let world = World(MadeUpSpeech(bread))
    var desk = try await world.start()
    func open(_ id: String, _ key: String?) async throws {
        let link = "steno://memo?id=\(id)&to=cursor" + (key.map { "&key=\($0)" } ?? "")
        await desk.open(try #require(URL(string: link).flatMap(Link.init)))
    }
    func record() async {
        world.microphone.hear(0, 4)
        await desk.stop()
    }

    // A website knows the form of the link, and not the key.
    for key in [nil, "guessed"] {
        try await open("a1", key)
        #expect(!desk.isRecording && desk.asking != nil)
        desk.deny()
    }
    #expect(world.phone.phases.isEmpty && !desk.allowsObsidian)

    try await open("a2", "c0ffee")
    #expect(!desk.isRecording)
    await desk.allow(try #require(desk.asking))
    #expect(desk.isRecording && desk.allowsObsidian && desk.asking == nil)
    // Nothing can be asked over a recording, and the link would do nothing.
    try await open("a3", "guessed")
    #expect(desk.asking == nil)
    await record()

    // Also after the app was closed.
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    desk = try world.desk(desk.steno)
    await desk.begin()
    try await open("a4", "c0ffee")
    #expect(desk.isRecording)
    await record()
    for key in [nil, "guessed"] {
        try await open("a5", key)
        #expect(!desk.isRecording && desk.asking != nil)
        desk.deny()
    }

    desk.forbidObsidian()
    #expect(!desk.allowsObsidian)
    try await open("a6", "c0ffee")
    #expect(!desk.isRecording && desk.asking != nil)
}

/// Proves that allowing a link without a key records that once, and keeps no permission.
@Test @MainActor func aLinkWithoutAKeyIsAllowedOnce() async throws {
    let world = World(MadeUpSpeech(bread))
    let desk = try await world.start()
    await desk.open(.memo(id: "a1", key: nil))
    await desk.allow(try #require(desk.asking))
    #expect(desk.isRecording && !desk.allowsObsidian)
}

/// Proves that only links that Steno knows do something.
@Test(arguments: [
    "steno://", "steno://memo", "steno://memo?id=", "steno://memo?to=cursor", "steno://memo?id=a%2Fb", "steno://delete?id=a1",
    "steno://delivered", "https://memo?id=a1", "steno://memo?id=" + String(repeating: "a", count: 65),
])
func otherLinksDoNothing(link: String) throws {
    #expect(Link(try #require(URL(string: link))) == nil)
}

/// Proves that a Memo comes through without Apple's model, with the owner's own words in it.
@Test @MainActor func appleIntelligenceIsOff() async throws {
    let world = World(MadeUpSpeech(bread))
    world.cleaner.isAvailable = false
    let desk = try await world.start()
    let lists = WordLists(dictionary: [], corrections: [Pair(from: "bread", to: "Brad")], replacements: [])
    try desk.steno.setWordLists(lists: lists)
    try await record(desk, world, to: .otherApp)
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.first?.cleaned == "buy Brad")
    #expect(world.cleaner.asked == 0)
}

/// Proves that text that iOS doesn't clean in the background is cleaned later, and that Shortcuts doesn't wait for that.
@Test @MainActor func appleHoldsTheModelBack() async throws {
    let world = World(MadeUpSpeech(bread))
    world.cleaner.isHeldBack = true
    let desk = try await world.start()
    try await record(desk, world, to: .otherApp)
    #expect(await desk.textOfLastMemo(cleaning: .milliseconds(200)) == "buy bread")
    #expect(desk.session?.isFinished == false)
    world.cleaner.isHeldBack = false
    await eventually("the Memo is clean") { desk.memos.first?.isFinished == true }
    #expect(await desk.textOfLastMemo() == "Buy bread.")
}

/// Proves that deleting a Call that is still being cleaned ends the work on it.
@Test @MainActor func aCallIsDeletedWhileItIsCleaned() async throws {
    let world = World(MadeUpSpeech(Room(words: bread.words, talking: [(0, 0.5, 2)])))
    world.cleaner.isHeldBack = true
    let desk = try await world.start()
    try await desk.startCall()
    world.microphone.hear(0, 4)
    await desk.stop()
    let session = try #require(desk.session)
    await eventually("it is heard") { session.isHeard && world.cleaner.asked > 0 }
    await desk.delete(try #require(desk.entries.first))
    world.cleaner.isHeldBack = false
    await eventually("the work ends") { session.isFinished }
    #expect(desk.entries.isEmpty)
}

/// Proves that Shortcuts gets an answer when the speech models aren't there, and that the Memo itself is kept.
@Test @MainActor func shortcutsDoesNotWaitForTheDownload() async throws {
    let world = World(MadeUpSpeech(bread, isDownloaded: false))
    let desk = try await world.start()
    #expect(desk.models == .missing)
    try await record(desk, world, to: .otherApp)
    #expect(await desk.textOfLastMemo(hearing: .milliseconds(200)) == nil)
    await desk.downloadModels()
    await eventually("the Memo is finished") { desk.memos.first?.isFinished == true }
    #expect(desk.memos.first?.cleaned == "Buy bread.")
}

/// Proves that a start without permission leaves nothing behind.
@Test @MainActor func theMicrophoneIsNotAllowed() async throws {
    let world = World(MadeUpSpeech(bread), microphone: MadeUpMicrophone(isAllowed: false))
    let desk = try await world.start()
    await #expect(throws: MicrophoneNotAllowed.self) { try await desk.startMemo() }
    await #expect(throws: MicrophoneNotAllowed.self) { try await desk.startCall() }
    await desk.refresh()
    #expect(desk.problem == .microphoneNotAllowed)
    #expect(desk.entries.isEmpty)
    #expect(world.phone.phases == [.recording, nil, .recording, nil])
}

/// Proves that Settings can take the permission back after a start from the Lock Screen.
@Test @MainActor func thePermissionIsThereAfterTheUnlock() async throws {
    let world = World(MadeUpSpeech(bread))
    world.permissions.allow(["c0ffee"])
    world.permissions.isLocked = true
    let desk = try await world.start()
    #expect(!desk.allowsObsidian)
    world.permissions.isLocked = false
    await desk.opened()
    #expect(desk.allowsObsidian)
}

/// Proves that a recording is heard when it starts just as the models are put away.
@Test @MainActor func aRecordingStartsWhileTheModelsAreUnloaded() async throws {
    let world = World(MadeUpSpeech(bread))
    world.phone.isOpen = false
    let desk = try await world.start()
    await world.speech.unloadSlowly()
    try await record(desk, world, id: "a1", to: .otherApp)
    while await !world.speech.waitsForUnload { await Task.yield() }
    try await record(desk, world, id: "a2", to: .otherApp)
    await world.speech.finishUnloading()
    await eventually("both are finished") { desk.memos.filter(\.isFinished).count == 2 }
    #expect(desk.memos.map(\.raw) == ["buy bread", "buy bread"])
}

/// Proves that a recording and loading in advance get the same model, that a failed load is tried again, and that a model
/// that is put away while it loads doesn't come back.
@Test @MainActor func aModelIsLoadedOnce() async throws {
    final class Model {}
    let shared = Shared<Model>()
    var (loads, atOnce, most) = (0, 0, 0)
    func load(fails: Bool = false) async throws {
        try await shared.load {
            (loads, atOnce) = (loads + 1, atOnce + 1)
            most = max(most, atOnce)
            defer { atOnce -= 1 }
            try await Task.sleep(for: .milliseconds(20))
            if fails { throw ModelFailed() }
            return Model()
        }
    }
    let first = Task { try await load(fails: true) }
    await Task.yield()
    let others = (0..<3).map { _ in Task { try await load(); return shared.model.map(ObjectIdentifier.init) } }
    await #expect(throws: ModelFailed.self) { try await first.value }
    var models: Set<ObjectIdentifier?> = []
    for other in others { models.insert(try await other.value) }
    #expect(models.count == 1 && !models.contains(nil))
    #expect(loads == 2 && most == 1)

    await shared.unload()
    let late = Task { try await load() }
    await Task.yield()
    await shared.unload()
    try await late.value
    #expect(shared.model == nil)
}
