#if os(iOS)
import StenoKit
import SwiftUI

/// The dictionary, corrections and text replacements.
public struct WordsScreen: View {
    let steno: Steno
    @State private var lists: WordLists
    @State private var term = ""
    @State private var correction = Pair(from: "", to: "")
    @State private var replacement = Pair(from: "", to: "")
    @State private var problem: Desk.Problem?

    public init(steno: Steno) {
        self.steno = steno
        _lists = State(initialValue: (try? steno.wordLists()) ?? WordLists(dictionary: [], corrections: [], replacements: []))
    }

    public var body: some View {
        Form {
            Section("Dictionary") {
                ForEach(lists.dictionary, id: \.self) { Text($0) }
                    .onDelete { lists.dictionary.remove(atOffsets: $0) }
                AddRow(isReady: !term.trimmed.isEmpty, add: addTerm) { TextField("Name or term", text: $term) }
            }
            pairs("Corrections", $lists.corrections, new: $correction, from: "Steno writes", to: "Should be")
            pairs("Text Replacements", $lists.replacements, new: $replacement, from: "You say", to: "Steno writes")
        }
        .autocorrectionDisabled()
        .navigationTitle("Words")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: lists) {
            do { try steno.setWordLists(lists: lists) } catch { problem = .notSaved }
        }
        .problemAlert($problem)
    }

    private func addTerm() {
        if !lists.dictionary.contains(term.trimmed) { lists.dictionary.append(term.trimmed) }
        term = ""
    }

    private func pairs(
        _ title: LocalizedStringKey, _ list: Binding<[Pair]>, new: Binding<Pair>, from: LocalizedStringKey, to: LocalizedStringKey
    ) -> some View {
        Section(title) {
            ForEach(Array(list.wrappedValue.enumerated()), id: \.offset) { _, pair in
                VStack(alignment: .leading, spacing: 2) {
                    Text(pair.from).foregroundStyle(.secondary)
                    Text(pair.to)
                }
            }
            .onDelete { list.wrappedValue.remove(atOffsets: $0) }
            let pair = Pair(from: new.wrappedValue.from.trimmed, to: new.wrappedValue.to.trimmed)
            AddRow(isReady: !pair.from.isEmpty && !pair.to.isEmpty) {
                // The newest one wins, so an old one for the same words would do nothing.
                list.wrappedValue.removeAll { $0.from.lowercased() == pair.from.lowercased() }
                list.wrappedValue.append(pair)
                new.wrappedValue = Pair(from: "", to: "")
            } fields: {
                TextField(from, text: new.from)
                TextField(to, text: new.to, axis: .vertical)
            }
        }
    }
}

private struct AddRow<Fields: View>: View {
    let isReady: Bool
    let add: () -> Void
    @ViewBuilder let fields: Fields

    var body: some View {
        HStack {
            VStack(spacing: 10) { fields }.onSubmit { if isReady { add() } }
            Button("Add", action: add).buttonStyle(.borderless).disabled(!isReady)
        }
    }
}

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}
#endif
