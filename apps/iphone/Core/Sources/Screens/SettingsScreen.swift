#if os(iOS)
import StenoKit
import SwiftUI

/// Where Memos go.
public struct SettingsScreen: View {
    let steno: Steno
    @State private var place: Place
    @State private var problem: Desk.Problem?

    public init(steno: Steno) {
        self.steno = steno
        _place = State(initialValue: (try? steno.place()) ?? .newNote)
    }

    public var body: some View {
        Form {
            Section {
                Picker("Put Memos in", selection: $place) {
                    Text("New note in Obsidian").tag(Place.newNote)
                    Text("Daily note in Obsidian").tag(Place.dailyNote)
                    Text("Cursor in Obsidian").tag(Place.cursor)
                    Text("Apple Notes or another app").tag(Place.elsewhere)
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } header: {
                Text("Put Memos in")
            } footer: {
                if place == .elsewhere {
                    Text("In Shortcuts, put “Record Memo and Get Text” before “Append to Note”.")
                }
            }
        }
        .navigationTitle("Settings")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: place) {
            do { try steno.setPlace(place: place) } catch { problem = .notSaved }
        }
        .problemAlert($problem)
    }
}
#endif
