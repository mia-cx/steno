#if os(iOS)
import StenoKit
import SwiftUI

public struct RecordingScreen: View {
    let desk: Desk

    public init(desk: Desk) { self.desk = desk }

    public var body: some View {
        if let session = desk.session {
            NavigationStack {
                ScrollView {
                    LiveText(session: session)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding()
                }
                .defaultScrollAnchor(.bottom, for: .sizeChanges)
                .overlay { if session.lines.isEmpty, session.pending.isEmpty { state(of: session) } }
                .safeAreaInset(edge: .bottom) { controls(for: session) }
                .navigationTitle(session.isMemo ? "Memo" : "Call")
                .navigationBarTitleDisplayMode(.inline)
            }
            .interactiveDismissDisabled()
        }
    }

    /// The first words take a few seconds, or longer when the models still load. Talking can start before that.
    @ViewBuilder private func state(of session: Session) -> some View {
        if desk.models == .ready {
            ContentUnavailableView("Listening", systemImage: "waveform")
        } else {
            ContentUnavailableView {
                Label("Recording", systemImage: "waveform")
            } description: {
                Text("The text follows when the speech models are ready.")
            } actions: {
                ModelsRow(desk: desk)
            }
        }
    }

    private func controls(for session: Session) -> some View {
        VStack(spacing: 12) {
            if let problem = desk.problem {
                VStack {
                    Label(problem.title, systemImage: "exclamationmark.triangle.fill").font(.headline)
                    Text(problem.advice).font(.subheadline).foregroundStyle(.secondary)
                }
                .multilineTextAlignment(.center)
            }
            if session.isPaused {
                Label("Paused by another app", systemImage: "pause.fill")
            } else {
                Text(session.startedAt, style: .timer).monospacedDigit().font(.title3)
            }
            Button(role: .destructive) { Task { await desk.stop() } } label: {
                Label("Stop", systemImage: "stop.fill").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(.red)
            .controlSize(.large)
        }
        .padding()
        .background(.background)
    }
}

private struct LiveText: View {
    let session: Session

    var body: some View {
        if session.isMemo {
            text(session.lines.first?.cleaned ?? "").font(.title3)
        } else {
            Turns(lines: lines, showsRaw: false, text: text)
        }
    }

    /// The first words have no Speaker yet, so they show with the first one.
    private var lines: [Line] {
        guard session.lines.isEmpty, !session.pending.isEmpty else { return session.lines }
        return [Line(number: 0, speaker: 0, name: nil, start: 0, raw: "", cleaned: "")]
    }

    private func text(_ line: Line) -> Text {
        line.number == lines.last?.number ? text(line.cleaned) : Text(line.cleaned)
    }

    /// The newest words can still change, so they are grey.
    private func text(_ known: String) -> Text {
        let pending = Text(session.pending).foregroundStyle(.secondary)
        if session.pending.isEmpty { return Text(known) }
        return known.isEmpty ? pending : Text("\(Text(known)) \(pending)")
    }
}
#endif
