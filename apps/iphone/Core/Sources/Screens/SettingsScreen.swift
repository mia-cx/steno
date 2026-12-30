#if os(iOS)
import StenoKit
import SwiftUI

/// Where Memos go, and whether Obsidian may start one.
public struct SettingsScreen: View {
    let desk: Desk
    @State private var destination: Destination
    @State private var problem: Desk.Problem?

    public init(desk: Desk) {
        self.desk = desk
        _destination = State(initialValue: (try? desk.steno.destination()) ?? .newNote)
    }

    public var body: some View {
        Form {
            Section {
                Picker("Put Memos in", selection: $destination) {
                    Text("New note in Obsidian").tag(Destination.newNote)
                    Text("Daily note in Obsidian").tag(Destination.dailyNote)
                    Text("Cursor in Obsidian").tag(Destination.cursor)
                    Text("Apple Notes or another app").tag(Destination.otherApp)
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } header: {
                Text("Put Memos in")
            } footer: {
                if destination == .otherApp {
                    Text("In Shortcuts, put “Record Memo and Get Text” before “Append to Note”.")
                }
            }
            if desk.allowsObsidian {
                Button("Stop Obsidian from Starting Recordings", role: .destructive) { desk.forbidObsidian() }
            }
        }
        .navigationTitle("Settings")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: destination) {
            do { try desk.steno.setDestination(destination: destination) } catch { problem = .notSaved }
        }
        .onAppear { desk.lookAtPermissions() }
        .problemAlert($problem)
    }
}
#endif
