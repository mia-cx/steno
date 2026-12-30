#if os(iOS)
import StenoKit
import SwiftUI

public struct HomeScreen: View {
    @Bindable var desk: Desk

    public init(desk: Desk) { self.desk = desk }

    public var body: some View {
        NavigationStack {
            History(desk: desk)
                .navigationTitle("Steno")
                .toolbar {
                    ToolbarItemGroup(placement: .topBarTrailing) {
                        NavigationLink { WordsScreen(steno: desk.steno) } label: { Label("Words", systemImage: "character.book.closed") }
                        NavigationLink { SettingsScreen(desk: desk) } label: { Label("Settings", systemImage: "gearshape") }
                    }
                }
                .safeAreaInset(edge: .bottom) { RecordButtons(desk: desk) }
        }
        .fullScreenCover(isPresented: .constant(desk.isRecording)) { RecordingScreen(desk: desk) }
        // The recording screen shows its own, because nothing can open over it.
        .problemAlert(.init(get: { desk.isRecording ? nil : desk.problem }, set: { desk.problem = $0 }))
        .alert(
            "Let Obsidian Start Recordings?", isPresented: .init(get: { desk.asking != nil }, set: { if !$0 { desk.deny() } }),
            presenting: desk.asking
        ) { asking in
            Button("Don’t Allow", role: .cancel) { desk.deny() }
            Button("Allow") { Task { await desk.allow(asking) } }
        } message: { _ in
            Text("Allow this only if you just pressed the microphone in Obsidian.")
        }
        // The first time takes most of a minute, and iOS pauses it when the screen turns off.
        .onChange(of: desk.isLoading, initial: true) { UIApplication.shared.isIdleTimerDisabled = desk.isLoading }
    }
}

extension Desk {
    fileprivate var isLoading: Bool {
        switch models {
        case .downloading, .preparing: true
        case .missing, .ready, .failed: false
        }
    }
}

struct History: View {
    let desk: Desk
    @State private var deleting: Entry?

    var body: some View {
        List {
            if desk.models != .ready, desk.models != .preparing || !desk.entries.isEmpty { ModelsRow(desk: desk) }
            ForEach(days, id: \.start) { day in
                Section(day.start.day) {
                    ForEach(day.entries) { entry in
                        NavigationLink { EntryScreen(desk: desk, entry: entry) } label: { EntryRow(entry: entry) }
                            .swipeActions(allowsFullSwipe: false) { Button("Delete", role: .destructive) { deleting = entry } }
                    }
                }
            }
        }
        .listStyle(.plain)
        .deletes($deleting, from: desk)
        .overlay {
            if desk.hasEntries, desk.entries.isEmpty, desk.models == .ready || desk.models == .preparing {
                ContentUnavailableView("Nothing Said Yet", systemImage: "waveform")
            }
        }
    }

    private var days: [(start: Date, entries: [Entry])] {
        Dictionary(grouping: desk.entries) { Calendar.current.startOfDay(for: $0.at) }
            .sorted { $0.key > $1.key }
            .map { (start: $0.key, entries: $0.value) }
    }
}

private struct EntryRow: View {
    let entry: Entry

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            switch entry {
            case .memo(let memo):
                if memo.cleaned.isEmpty {
                    Text(memo.isFinished ? "Nothing heard" : "Writing").foregroundStyle(.secondary)
                } else {
                    Text(memo.cleaned).lineLimit(3)
                }
                Label("\(time), \(memo.whereabouts)", systemImage: "mic")
                    .labelStyle(CompactLabel())
            case .call(let call):
                ForEach(call.firstLines, id: \.number) { line in
                    Text("\(Text(line.speakerName).foregroundStyle(line.speakerColor)): \(line.cleaned)").lineLimit(1)
                }
                if call.firstLines.isEmpty {
                    Text(call.isFinished ? "Nothing heard" : "Writing").foregroundStyle(.secondary)
                }
                Label("\(time), \(call.length)", systemImage: "person.2").labelStyle(CompactLabel())
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    private var time: String { entry.at.formatted(date: .omitted, time: .shortened) }
}

/// Small and grey, with the icon right beside the text.
private struct CompactLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            configuration.icon
            configuration.title
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
    }
}

/// What the speech models need from the owner, or what they are doing.
struct ModelsRow: View {
    let desk: Desk

    var body: some View {
        switch desk.models {
        case .missing: button("Download Speech Models")
        case .failed: button("Try the Speech Models Again")
        case .downloading(let part): ProgressView("Downloading speech models", value: part)
        case .preparing: ProgressView { Text("Preparing speech models") }.progressViewStyle(InlineProgress())
        case .ready: EmptyView()
        }
    }

    private func button(_ title: LocalizedStringKey) -> some View {
        Button { Task { await desk.downloadModels() } } label: {
            LabeledContent { Text("0.7 GB") } label: { Label(title, systemImage: "arrow.down.circle") }
        }
    }
}

struct InlineProgress: ProgressViewStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 8) {
            ProgressView().progressViewStyle(.circular)
            configuration.label.foregroundStyle(.secondary)
        }
    }
}

struct RecordButtons: View {
    let desk: Desk
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        let layout = size.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 12))
        layout {
            Button { Task { try? await desk.startMemo() } } label: { label("Record Memo", "mic.fill") }
                .buttonStyle(.borderedProminent)
            Button { Task { try? await desk.startCall() } } label: { label("Record Call", "person.2.fill") }
                .buttonStyle(.bordered)
        }
        .controlSize(.large)
        .padding(.horizontal)
        .padding(.vertical, 10)
        .background(.background)
    }

    private func label(_ title: LocalizedStringKey, _ icon: String) -> some View {
        Label(title, systemImage: icon).lineLimit(1).minimumScaleFactor(0.7).frame(maxWidth: .infinity)
    }
}
#endif
