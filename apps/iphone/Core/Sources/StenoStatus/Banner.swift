import SwiftUI

/// What the Lock Screen shows of a recording.
public struct Banner<Stop: View>: View {
    let status: Status
    let stop: Stop

    /// Only the widget knows the action that stops a recording.
    public init(status: Status, @ViewBuilder stop: () -> Stop) { (self.status, self.stop) = (status, stop()) }

    public var body: some View {
        HStack(spacing: 12) {
            Image(systemName: status.icon).font(.title2).foregroundStyle(status.color)
            VStack(alignment: .leading) {
                Text(status.title).font(.headline)
                Detail(status: status)
            }
            Spacer()
            stop
        }
        .padding()
    }
}

/// How long it records already, or what happens instead.
public struct Detail: View {
    let status: Status

    public init(status: Status) { self.status = status }

    public var body: some View {
        Group {
            switch status.phase {
            case .recording: Text(status.startedAt, style: .timer).monospacedDigit()
            case .paused: Text("Paused")
            case .writing: Text("Writing")
            case .waiting: Text("Open Steno to finish")
            }
        }
        .foregroundStyle(.secondary)
    }
}

extension Status {
    public var title: LocalizedStringKey { isMemo ? "Memo" : "Call" }

    public var icon: String {
        switch phase {
        case .recording: isMemo ? "mic.fill" : "person.2.fill"
        case .paused: "pause.fill"
        case .writing: "text.append"
        case .waiting: "arrow.up.forward.app"
        }
    }

    public var color: Color { phase == .recording ? .red : .primary }
}
