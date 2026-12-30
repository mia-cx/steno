// Draws every screen into pictures: light and dark, and with the largest text. No window ever shows, and nothing plays or
// listens. The words in them are made up.
// usage: captures <folder> [largest | toolbars]
#if os(iOS)
import Screens
import StenoKit
import SwiftUI
import UIKit

struct Silence: Microphone {
    func start() async throws -> AsyncStream<Sound> { AsyncStream { _ in } }
    func stop() async {}
}

struct NoModels: SpeechModels {
    var isDownloaded: Bool { true }
    func load(tellsSpeakersApart: Bool, step: @escaping @Sendable (LoadStep) -> Void) async throws {
        try await Task.sleep(for: .seconds(1_000))
    }
    func unload() async {}
    func hearWords(_ samples: [Float], isFirst: Bool, isLast: Bool) async throws -> (tokens: [Token], until: UInt64) { ([], 0) }
    func hearSpeakers(_ samples: [Float], isFirst: Bool, isLast: Bool) async throws -> [Float] { [] }
    func hearVoice(_ samples: [Float], isFirst: Bool) async throws -> [Float] { [] }
}

struct NoCleaner: CleaningModel {
    var isAvailable: Bool { false }
    func answer(_ prompt: String, instructions: String) async throws -> String { "" }
}

struct Allowed: Permissions {
    var keys: Set<String> = []
    func allowedKeys() -> Set<String> { keys }
    func allow(_ keys: Set<String>) {}
}

@MainActor final class NoPhone: Phone {
    var isOpen: Bool { false }
    func open(_ link: URL) async -> Bool { false }
    func show(_ status: Status?) async {}
    func finishInBackground(_ work: @escaping @MainActor () async -> Void) {}
}

final class Keys: KeyStore, @unchecked Sendable {
    private var key = Data()
    func read(name: String) throws(KeyError) -> Data { key }
    func write(name: String, key: Data) throws(KeyError) { self.key = key }
}

let talk: [(speaker: Int, raw: String, cleaned: String)] = [
    (0, "so uh if we put the beds along the wall we keep the path free", "So if we put the beds along the wall, we keep the path free."),
    (1, "and the the compost goes behind the shed", "And the compost goes behind the shed."),
    (0, "then i'll order wood for three beds", "Then I'll order wood for three beds."),
    (2, "wacht even drie of vier", "Wacht even, drie of vier?"),
    (1, "three um the fourth one can wait until spring", "Three. The fourth one can wait until spring."),
]

/// A Call in the store, heard by a model that says what is in `talk`.
func call(in steno: Steno) throws -> Int64 {
    let call = try steno.startCall()
    try call.append(samples: [Float](repeating: 0, count: 28 * 16_000))
    try call.stop()
    _ = try call.startHearing()
    var isDone = false
    while !isDone {
        switch try call.nextStep() {
        case .words(let samples, _, _):
            let tokens = talk.enumerated().flatMap { turn, said in
                said.raw.split(separator: " ").enumerated().map { place, word in
                    let start = UInt64(turn * 80_000 + place * 4_800 + 4_800)
                    return Token(text: " \(word)", start: start, end: start + 4_800)
                }
            }
            _ = try call.hearWords(tokens: samples.isEmpty ? [] : tokens, until: UInt64(samples.count))
        case .speakers(let samples, _, _):
            let frames = 0..<samples.count / 160
            let levels = frames.flatMap { frame in (0..<8).map { Float($0 == talk[min(frame / 500, talk.count - 1)].speaker ? 1 : 0) } }
            _ = try call.hearSpeakers(levels: levels)
        case .voice, .wait: break
        case .done: isDone = true
        }
    }
    while let piece = call.nextPiece() { _ = try call.clean(answer: talk.first { $0.raw == piece }?.cleaned) }
    let id = call.callId()!
    try steno.nameSpeaker(call: id, speaker: 0, name: "Noor")
    try steno.nameSpeaker(call: id, speaker: 1, name: "Sam")
    return id
}

func memo(_ id: String, _ at: Date, _ raw: String, _ cleaned: String, _ delivery: Delivery, _ destination: Destination = .newNote) -> Entry {
    .memo(memo: Memo(id: id, at: at, raw: raw, cleaned: cleaned, destination: destination, delivery: delivery, isFinished: true))
}

@MainActor func captureAll(to folder: URL, as variant: String?) async throws {
    let store = URL.temporaryDirectory.appending(path: "steno-captures-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: store) }
    let steno = try Steno.open(folder: store.path, keys: Keys())
    let phone = NoPhone()
    func desk(_ steno: Steno, _ permissions: Allowed = Allowed()) -> Desk {
        Desk(
            steno: steno, microphone: Silence(), speech: NoModels(), cleaner: NoCleaner(), permissions: permissions, phone: phone)
    }

    let empty = desk(steno)
    (empty.hasEntries, empty.models) = (true, .ready)
    let first = desk(steno)
    (first.hasEntries, first.models) = (true, .missing)

    let id = try call(in: steno)
    let lines = try steno.callLines(call: id)
    let today = Calendar.current.startOfDay(for: .now)
    let garden = Entry.call(call: Call(id: id, at: today + 39_600, seconds: 2_520, isFinished: true, firstLines: Array(lines.prefix(3))))
    let chapter = memo(
        "3", today - 26_000, "",
        "Chapter two starts with the letter. It's raining, the lamp flickers, and Mara reads the first line three times before she understands that it wasn't written to her.",
        .delivered, .dailyNote)
    let train = memo(
        "1", today + 52_320, "remember to ask sam about the uh the projector cable",
        "Remember to ask Sam about the projector cable.", .sent)
    let full = desk(steno)
    (full.hasEntries, full.models) = (true, .ready)
    full.entries = [
        train, memo("2", today + 50_700, "", "Ik heb de sleutel bij de buren gelegd, dus je kunt er gewoon in.", .delivered), garden, chapter,
        memo("4", today - 60_000, "", "On my way.", .delivered, .otherApp),
    ]

    let lists = WordLists(
        dictionary: ["Daedalus", "Mara", "Nemotron", "Noor", "Obsidian"],
        corrections: [Pair(from: "oh city in", to: "Obsidian"), Pair(from: "text aisle", to: "Textile")],
        replacements: [Pair(from: "my address", to: "Voorbeeldstraat 12, 1234 AB Utrecht")])
    try steno.setWordLists(lists: lists)

    let calling = desk(steno)
    calling.models = .ready
    try await calling.startCall()
    calling.session?.lines = lines
    calling.session?.pending = "and the hose"
    let loading = desk(steno)
    let waiting = try steno.startMemo(id: "waiting", destination: .newNote)!
    loading.session = Session(waiting, startedAt: .now, isRecording: true)
    loading.models = .preparing
    let dictating = desk(steno)
    dictating.models = .ready
    dictating.session = Session(waiting, startedAt: .now, isRecording: true)
    dictating.session?.lines = [Line(number: 0, speaker: 0, name: nil, start: 0, raw: "", cleaned: "Remember to ask Sam about the projector cable.")]
    dictating.session?.pending = "and bring the"

    let isFull = desk(steno)
    isFull.models = .ready
    isFull.session = Session(waiting, startedAt: .now, isRecording: true)
    isFull.session?.lines = dictating.session?.lines ?? []
    isFull.problem = .diskFull

    let noted = try Steno.open(folder: store.appending(path: "notes").path, keys: Keys())
    try noted.setDestination(destination: .otherApp)

    let banners = VStack(spacing: 12) {
        ForEach([Status.Phase.recording, .paused, .writing, .waiting], id: \.self) { phase in
            Banner(status: Status(isMemo: phase != .writing, startedAt: .now, phase: phase)) {
                if phase == .recording || phase == .paused {
                    Button {} label: { Label("Stop", systemImage: "stop.fill").labelStyle(.iconOnly) }.tint(.red).buttonStyle(.bordered)
                }
            }
            .background(.background, in: .rect(cornerRadius: 24))
        }
    }
    .padding()
    .frame(maxHeight: .infinity)
    .background(.gray.opacity(0.3))

    let questioned = desk(steno)
    (questioned.hasEntries, questioned.models, questioned.entries) = (true, .ready, full.entries)
    questioned.asking = Desk.Asking(id: "a1", key: "c0ffee")

    var screens: [(String, AnyView)] = [
        ("home-obsidian-question", AnyView(HomeScreen(desk: questioned))),
        ("home", AnyView(HomeScreen(desk: full))),
        ("home-empty", AnyView(HomeScreen(desk: empty))),
        ("home-first-start", AnyView(HomeScreen(desk: first))),
        ("recording-memo", AnyView(RecordingScreen(desk: dictating))),
        ("recording-loading", AnyView(RecordingScreen(desk: loading))),
        ("recording-call", AnyView(RecordingScreen(desk: calling))),
        ("memo", AnyView(NavigationStack { EntryScreen(desk: full, entry: train) })),
        ("memo-raw", AnyView(NavigationStack { EntryScreen(desk: full, entry: train, showsRaw: true) })),
        ("call", AnyView(NavigationStack { EntryScreen(desk: full, entry: garden) })),
        ("words", AnyView(NavigationStack { WordsScreen(steno: steno) })),
        ("settings", AnyView(NavigationStack { SettingsScreen(desk: full) })),
        ("settings-more", AnyView(NavigationStack { SettingsScreen(desk: desk(noted, Allowed(keys: ["c0ffee"]))) })),
        ("recording-full-iphone", AnyView(RecordingScreen(desk: isFull))),
        ("lock-screen", AnyView(banners)),
        ("locked", AnyView(LaunchProblem(problem: .KeyMissing(message: "")) {})),
    ]
    // A question is all glass, so only the look of iOS 18 can show it.
    let inOldLook = ["home", "home-obsidian-question", "memo", "call"]
    screens.removeAll { variant == "toolbars" ? !inOldLook.contains($0.0) : $0.0 == "home-obsidian-question" }
    let size: UIContentSizeCategory = variant == "largest" ? .accessibilityExtraExtraExtraLarge : .large
    for (name, screen) in screens {
        for (look, style) in [("light", UIUserInterfaceStyle.light), ("dark", .dark)] {
            let file = [name, look, variant].compactMap(\.self).joined(separator: "-")
            try await capture(screen, style, size).write(to: folder.appending(path: "\(file).png"))
        }
    }
}

/// As large as the screen of an iPhone 15 Pro Max.
@MainActor func capture(_ screen: AnyView, _ style: UIUserInterfaceStyle, _ size: UIContentSizeCategory) async throws -> Data {
    let frame = CGRect(x: 0, y: 0, width: 430, height: 932)
    let window = UIWindow(frame: frame)
    window.overrideUserInterfaceStyle = style
    window.traitOverrides.preferredContentSizeCategory = size
    window.traitOverrides.userInterfaceIdiom = .phone
    window.traitOverrides.horizontalSizeClass = .compact
    window.rootViewController = UIHostingController(rootView: screen)
    // It has no Mac window behind it, so this only makes SwiftUI draw.
    window.isHidden = false
    precondition(macWindows() == 0, "Nothing may show on this Mac.")
    window.layoutIfNeeded()
    try await Task.sleep(for: .milliseconds(100))
    // Without a screen UIKit opens a question and never puts it on top, so this does.
    if let question = window.rootViewController?.presentedViewController?.view {
        let shade = UIView(frame: frame)
        shade.backgroundColor = .black.withAlphaComponent(0.2)
        let size = question.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        // Its own background is glass or blurred, and those can't be drawn here.
        question.backgroundColor = .secondarySystemBackground
        question.layer.cornerRadius = 28
        question.clipsToBounds = true
        window.addSubview(shade)
        window.addSubview(question)
        question.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            question.centerXAnchor.constraint(equalTo: window.centerXAnchor), question.centerYAnchor.constraint(equalTo: window.centerYAnchor),
            question.widthAnchor.constraint(equalToConstant: size.width), question.heightAnchor.constraint(equalToConstant: size.height),
        ])
    }
    precondition(macWindows() == 0, "Nothing may show on this Mac.")
    window.layoutIfNeeded()
    let format = UIGraphicsImageRendererFormat()
    format.scale = 2
    let image = UIGraphicsImageRenderer(bounds: frame, format: format).image { window.layer.render(in: $0.cgContext) }
    window.isHidden = true
    guard let data = image.pngData() else { throw CocoaError(.fileWriteUnknown) }
    return data
}

// Catalyst draws through AppKit. As a prohibited app this one never gets a place in the Dock, or the focus.
let app = (NSClassFromString("NSApplication") as? NSObject.Type)?.value(forKey: "sharedApplication") as? NSObject
app?.setValue(2, forKey: "activationPolicy")
@MainActor func macWindows() -> Int { (app?.value(forKey: "windows") as? [NSObject])?.count ?? 0 }

// UIKit wants to tell AppKit about every new scene, and fails because this one isn't on a screen.
let helper: AnyClass? = NSClassFromString("UINSUIKitBackgroundingController")
let nothing: @convention(block) (AnyObject, AnyObject) -> Void = { _, _ in }
class_replaceMethod(helper, NSSelectorFromString("_sceneWillConnect:"), imp_implementationWithBlock(nothing), "v@:@")

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
try await captureAll(to: folder, as: CommandLine.arguments.dropFirst(2).first)
#endif
