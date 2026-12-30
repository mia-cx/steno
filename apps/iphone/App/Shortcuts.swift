import AppIntents

/// Puts the actions in Shortcuts, Siri and the list for the Action button, without any setup.
struct StenoShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: RecordMemo(), phrases: ["Record a memo with \(.applicationName)"], shortTitle: "Record Memo", systemImageName: "mic")
        AppShortcut(
            intent: RecordCall(), phrases: ["Record a call with \(.applicationName)"], shortTitle: "Record Call",
            systemImageName: "person.2")
        AppShortcut(
            intent: RecordMemoAndGetText(), phrases: ["Get a memo from \(.applicationName)"], shortTitle: "Record Memo and Get Text",
            systemImageName: "text.quote")
    }
}
