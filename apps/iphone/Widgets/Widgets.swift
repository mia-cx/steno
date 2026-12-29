import ActivityKit
import AppIntents
import StenoStatus
import SwiftUI
import WidgetKit

@main
struct StenoWidgets: WidgetBundle {
    var body: some Widget {
        RecordingActivity()
        MemoControl()
        CallControl()
    }
}

struct MemoControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "cx.mia.steno.phone.memo") {
            ControlWidgetButton(action: RecordMemo()) { Label("Record Memo", systemImage: "mic.fill") }
        }
        .displayName("Record Memo")
    }
}

struct CallControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "cx.mia.steno.phone.call") {
            ControlWidgetButton(action: RecordCall()) { Label("Record Call", systemImage: "person.2.fill") }
        }
        .displayName("Record Call")
    }
}

/// Shows on the Lock Screen and in the Dynamic Island. Never what was said, because everybody can read those.
struct RecordingActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: RecordingAttributes.self) { context in
            HStack(spacing: 12) {
                Image(systemName: context.state.icon).font(.title2).foregroundStyle(context.state.color)
                VStack(alignment: .leading) {
                    Text(context.state.title).font(.headline)
                    detail(context.state)
                }
                Spacer()
                stop(context.state)
            }
            .padding()
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Image(systemName: context.state.icon).font(.title2).foregroundStyle(context.state.color)
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack {
                        Text(context.state.title).font(.headline)
                        detail(context.state)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) { stop(context.state) }
            } compactLeading: {
                Image(systemName: context.state.icon).foregroundStyle(context.state.color)
            } compactTrailing: {
                if context.state.phase == .recording { timer(context.state).frame(maxWidth: 52) }
            } minimal: {
                Image(systemName: context.state.icon).foregroundStyle(context.state.color)
            }
        }
    }

    @ViewBuilder private func detail(_ state: Status) -> some View {
        switch state.phase {
        case .recording: timer(state)
        case .paused: Text("Paused by another app").foregroundStyle(.secondary)
        case .writing: Text("Writing").foregroundStyle(.secondary)
        case .ready: Text("Tap to put it in Obsidian").foregroundStyle(.secondary)
        }
    }

    private func timer(_ state: Status) -> some View {
        Text(state.startedAt, style: .timer).monospacedDigit().foregroundStyle(.secondary)
    }

    @ViewBuilder private func stop(_ state: Status) -> some View {
        if state.phase == .recording || state.phase == .paused {
            Button(intent: StopRecording()) { Label("Stop", systemImage: "stop.fill").labelStyle(.iconOnly) }
                .tint(.red)
        }
    }
}

extension Status {
    var title: LocalizedStringKey { isMemo ? "Memo" : "Call" }

    var icon: String {
        switch phase {
        case .recording: isMemo ? "mic.fill" : "person.2.fill"
        case .paused: "pause.fill"
        case .writing: "text.append"
        case .ready: "checkmark"
        }
    }

    var color: Color { phase == .recording ? .red : .primary }
}
