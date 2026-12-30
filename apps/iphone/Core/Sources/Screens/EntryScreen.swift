#if os(iOS)
import StenoKit
import SwiftUI

/// One Memo or Call, with its raw and its cleaned text.
public struct EntryScreen: View {
    let desk: Desk
    let entry: Entry
    @State private var showsRaw = false
    @State private var lines: [Line] = []
    @State private var renaming: Line?
    @State private var name = ""
    @State private var deleting: Entry?
    @Environment(\.dismiss) private var dismiss

    public init(desk: Desk, entry: Entry, showsRaw: Bool = false) {
        (self.desk, self.entry) = (desk, entry)
        _showsRaw = State(initialValue: showsRaw)
        // Here and not later, so that the screen never opens empty.
        if case .call(let call) = entry { _lines = State(initialValue: (try? desk.steno.callLines(call: call.id)) ?? []) }
    }

    /// The newest version, because it can be cleaned or delivered while it shows.
    private var current: Entry { desk.entries.first { $0.id == entry.id } ?? entry }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Picker("Text", selection: $showsRaw) {
                    Text("Cleaned").tag(false)
                    Text("Raw").tag(true)
                }
                .pickerStyle(.segmented)
                switch current {
                case .memo(let memo):
                    Text(showsRaw ? memo.raw : memo.cleaned).textSelection(.enabled)
                    if memo.destination != .otherApp, memo.isFinished, !memo.cleaned.isEmpty { delivery(of: memo) }
                case .call:
                    Turns(lines: lines, showsRaw: showsRaw, text: { Text(showsRaw ? $0.raw : $0.cleaned) }) { line in
                        (renaming, name) = (line, line.name ?? "")
                    }
                    .textSelection(.enabled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .navigationTitle(current.at.formatted(date: .abbreviated, time: .shortened))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = text }.disabled(text.isEmpty)
                ShareLink(item: text).disabled(text.isEmpty)
                Button("Delete", systemImage: "trash", role: .destructive) { deleting = current }
            }
        }
        .deletes($deleting, from: desk) { dismiss() }
        .onChange(of: current) { reload() }
        .alert("Name This Speaker", isPresented: .init(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("Name", text: $name)
            Button("Cancel", role: .cancel) {}
            Button("Save Name", action: rename)
        }
    }

    @ViewBuilder private func delivery(of memo: Memo) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(memo.whereabouts).foregroundStyle(.secondary)
            Spacer()
            if memo.delivery != .delivered {
                Button(memo.delivery == .sent ? "Send Again" : "Send") { Task { await desk.send(memo) } }
            }
        }
        .font(.subheadline)
    }

    private var text: String {
        switch current {
        case .memo(let memo): showsRaw ? memo.raw : memo.cleaned
        case .call: lines.map { "\($0.speakerName): \(showsRaw ? $0.raw : $0.cleaned)" }.joined(separator: "\n")
        }
    }

    private func reload() {
        if case .call(let call) = entry { lines = (try? desk.steno.callLines(call: call.id)) ?? lines }
    }

    private func rename() {
        guard case .call(let call) = entry, let line = renaming, !name.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        do { try desk.steno.nameSpeaker(call: call.id, speaker: line.speaker, name: name) } catch { desk.problem = .notSaved }
        reload()
        Task { await desk.refresh() }
    }
}

/// Who said what.
struct Turns: View {
    let lines: [Line]
    let showsRaw: Bool
    let text: (Line) -> Text
    var rename: ((Line) -> Void)?

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 16) {
            ForEach(lines, id: \.number) { line in
                VStack(alignment: .leading, spacing: 2) {
                    if let rename {
                        Button { rename(line) } label: { name(of: line) }
                            .buttonStyle(.plain)
                            .accessibilityHint("Names this Speaker")
                    } else {
                        name(of: line)
                    }
                    text(line)
                }
            }
        }
    }

    private func name(of line: Line) -> some View {
        Text(line.speakerName).font(.subheadline.bold()).foregroundStyle(line.speakerColor)
    }
}
#endif
