import CallCore
import SwiftUI

struct WordListsView: View {
    @Binding var lists: WordLists
    @Environment(\.dismiss) private var dismiss
    @State private var word = ""
    @State private var correction = WordLists.Pair(from: "", to: "")
    @State private var replacement = WordLists.Pair(from: "", to: "")

    var body: some View {
        NavigationStack {
            Form {
                Section("Dictionary") {
                    ForEach(lists.dictionary, id: \.self) { Text($0) }
                        .onDelete { lists.dictionary.remove(atOffsets: $0) }
                    HStack {
                        TextField("Name or term", text: $word).onSubmit(addWord)
                        addButton("Add to dictionary", isReady: !word.isEmpty, action: addWord)
                    }
                }
                pairs("Corrections", $lists.corrections, new: $correction, from: "Heard as", to: "Write as", add: "Add correction")
                pairs("Text replacements", $lists.replacements, new: $replacement, from: "Say", to: "Write", add: "Add text replacement")
            }
            .autocorrectionDisabled()
            .navigationTitle("Words")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }

    private func addWord() {
        let term = word.trimmingCharacters(in: .whitespaces)
        if !term.isEmpty, !lists.dictionary.contains(term) { lists.dictionary.append(term) }
        word = ""
    }

    private func pairs(
        _ title: LocalizedStringKey, _ list: Binding<[WordLists.Pair]>, new: Binding<WordLists.Pair>,
        from: LocalizedStringKey, to: LocalizedStringKey, add: LocalizedStringKey
    ) -> some View {
        Section(title) {
            ForEach(list.wrappedValue) { pair in LabeledContent(pair.from, value: pair.to) }
                .onDelete { list.wrappedValue.remove(atOffsets: $0) }
            HStack {
                VStack {
                    TextField(from, text: new.from)
                    Divider()
                    TextField(to, text: new.to, axis: .vertical)
                }
                addButton(add, isReady: !new.wrappedValue.from.isEmpty && !new.wrappedValue.to.isEmpty) {
                    list.wrappedValue.append(new.wrappedValue)
                    new.wrappedValue = WordLists.Pair(from: "", to: "")
                }
            }
        }
    }

    private func addButton(_ title: LocalizedStringKey, isReady: Bool, action: @escaping () -> Void) -> some View {
        Button(title, systemImage: "plus.circle.fill", action: action)
            .labelStyle(.iconOnly)
            .imageScale(.large)
            .buttonStyle(.borderless)
            .disabled(!isReady)
    }
}
