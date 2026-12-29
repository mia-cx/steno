#if os(iOS)
import StenoKit
import SwiftUI

extension Entry: Identifiable {
    public var id: String {
        switch self {
        case .memo(let memo): memo.id
        case .call(let call): "call \(call.id)"
        }
    }

    var at: Date {
        switch self {
        case .memo(let memo): memo.at
        case .call(let call): call.at
        }
    }
}

extension Memo {
    var whereabouts: String {
        switch (destination, delivery) {
        case (.otherApp, _): "Memo"
        case (_, .waiting): "Not in Obsidian yet"
        case (_, .sent): "Obsidian didn’t answer"
        case (_, .delivered): "In Obsidian"
        }
    }
}

extension Call {
    var length: String { Duration.seconds(seconds).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 1)) }
}

extension Line {
    private static let colors: [Color] = [.blue, .orange, .green, .purple, .pink, .teal, .brown, .indigo]

    var speakerName: String { name ?? "Speaker \(speaker + 1)" }
    /// Darker in light mode and lighter in dark mode, because names are small.
    var speakerColor: Color { Self.colors[Int(speaker) % Self.colors.count].mix(with: .primary, by: 0.4) }
}

extension Date {
    /// "Today", "Yesterday", or the date.
    var day: String {
        let formatter = DateFormatter()
        (formatter.dateStyle, formatter.timeStyle) = (.full, .none)
        formatter.doesRelativeDateFormatting = true
        return formatter.string(from: self)
    }
}

extension Desk.Problem {
    var title: LocalizedStringKey {
        switch self {
        case .microphoneNotAllowed: "Steno Can’t Use the Microphone"
        case .microphoneFailed: "The Microphone Didn’t Start"
        case .cutOff: "iOS Stopped the Recording"
        case .diskFull: "Your iPhone Is Full"
        case .noObsidian: "Obsidian Isn’t on This iPhone"
        case .notSaved: "Steno Couldn’t Save This"
        }
    }

    var advice: LocalizedStringKey {
        switch self {
        case .microphoneNotAllowed: "Allow it in Settings, and record again."
        case .microphoneFailed: "Close other apps that record, and try again."
        case .cutOff: "Everything until then is saved."
        case .diskFull: "Free some space now, and the recording goes on without a gap."
        case .noObsidian: "The Memo stays in Steno. Install Obsidian with the Steno plugin, or choose another place in Settings."
        case .notSaved: "Try again. If it keeps happening, restart Steno."
        }
    }
}

extension View {
    /// Asks first, because nothing brings it back.
    func deletes(_ entry: Binding<Entry?>, from desk: Desk, then: @escaping () -> Void = {}) -> some View {
        let isMemo = if case .memo = entry.wrappedValue { true } else { false }
        return confirmationDialog(
            isMemo ? "Delete This Memo?" : "Delete This Call?",
            isPresented: .init(get: { entry.wrappedValue != nil }, set: { if !$0 { entry.wrappedValue = nil } }),
            titleVisibility: .visible, presenting: entry.wrappedValue
        ) { chosen in
            Button(isMemo ? "Delete Memo" : "Delete Call", role: .destructive) {
                then()
                Task { await desk.delete(chosen) }
            }
        }
    }

    func problemAlert(_ problem: Binding<Desk.Problem?>) -> some View {
        alert(
            problem.wrappedValue?.title ?? "", isPresented: .init(get: { problem.wrappedValue != nil }, set: { if !$0 { problem.wrappedValue = nil } }),
            presenting: problem.wrappedValue
        ) { shown in
            if shown == .microphoneNotAllowed, let settings = URL(string: UIApplication.openSettingsURLString) {
                Button("Open Settings") { UIApplication.shared.open(settings) }
                Button("Cancel", role: .cancel) {}
            } else {
                Button("OK", role: .cancel) {}
            }
        } message: { Text($0.advice) }
    }
}
#endif
