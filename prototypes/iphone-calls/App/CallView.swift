import CallCore
import SwiftUI

struct CallView: View {
    @Bindable var recorder: Recorder
    @State private var showsWords = false
    @State private var showsRaw = false

    var body: some View {
        NavigationStack {
            TranscriptView(transcript: recorder.transcript, isRecording: recorder.phase == .recording, isJustMe: recorder.isJustMe, cleaning: showsRaw ? nil : recorder.cleaning)
                .navigationTitle("Steno")
                .toolbar {
                    if recorder.phase == .idle {
                        ToolbarItem(placement: .topBarLeading) {
                            Button("Words", systemImage: "character.book.closed") { showsWords = true }
                        }
                        ToolbarItem(placement: .topBarTrailing) { languageMenu }
                    }
                }
                .sheet(isPresented: $showsWords) { WordListsView(lists: $recorder.lists) }
                .safeAreaInset(edge: .top) {
                    if !recorder.transcript.lines.isEmpty {
                        Picker("Transcript", selection: $showsRaw) {
                            Text("Cleaned").tag(false)
                            Text("Raw").tag(true)
                        }
                        .pickerStyle(.segmented)
                        .padding(.horizontal)
                    }
                }
                .safeAreaInset(edge: .bottom) { controls.padding().background(.bar) }
        }
    }

    private var languageMenu: some View {
        Picker("Language", selection: Binding(get: { recorder.language }, set: { recorder.choose($0) })) {
            ForEach(Recorder.languages, id: \.self) { code in
                Text(code == "auto" ? "Any language" : Locale.current.localizedString(forLanguageCode: code) ?? code).tag(code)
            }
        }
    }

    private var controls: some View {
        VStack(spacing: 12) {
            if let problem = recorder.problem { Text(problem).frame(maxWidth: .infinity, alignment: .leading) }
            switch recorder.phase {
            case .idle:
                modelStatus
                if let result = recorder.result { ResultView(result: result) }
                Toggle("Just me", isOn: $recorder.isJustMe)
                wideButton("Start recording") { await recorder.start() }
            case .starting:
                ProgressView()
            case .recording:
                modelStatus
                HStack {
                    Text(recorder.startedAt, style: .timer).monospacedDigit()
                    Spacer()
                    if recorder.models == .ready {
                        Text("\(Int(recorder.lag.rounded())) s behind").foregroundStyle(.secondary)
                    }
                }
                wideButton("Stop recording", role: .destructive) { await recorder.stop() }
            case .finishing:
                ProgressView("Finishing")
            }
        }
    }

    @ViewBuilder private var modelStatus: some View {
        switch recorder.models {
        case .missing:
            Button("Download models (0.7 GB)") { recorder.load() }
        case .downloading(let fraction):
            ProgressView("Downloading models", value: fraction)
        case .preparing:
            HStack(spacing: 8) {
                ProgressView()
                Text("Preparing models").foregroundStyle(.secondary)
            }
        case .failed(let message):
            Text(message).frame(maxWidth: .infinity, alignment: .leading)
            Button("Try again") { recorder.load() }
        case .ready:
            EmptyView()
        }
    }

    private func wideButton(_ title: LocalizedStringKey, role: ButtonRole? = nil, action: @escaping () async -> Void) -> some View {
        Button(role: role) { Task { await action() } } label: { Text(title).frame(maxWidth: .infinity) }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
    }
}

private struct ResultView: View {
    let result: Recorder.Result

    var body: some View {
        Grid(alignment: .leading, verticalSpacing: 6) {
            row("Length", Duration.seconds(result.seconds).formatted(.time(pattern: .minuteSecond)))
            row("Words while locked", "\(result.wordsWhileLocked) of \(result.words)")
            if let seconds = result.firstAudioAfter { row("Microphone on after", seconds.formatted(.number.precision(.fractionLength(1))) + " s") }
            if let seconds = result.caughtUpAfter { row("Text live after", seconds.formatted(.number.precision(.fractionLength(1))) + " s") }
            row("Most behind", "\(Int(result.mostBehind.rounded())) s")
            row("Battery used", result.batteryUsed.formatted(.percent.precision(.fractionLength(0))))
        }
        .font(.subheadline)
    }

    private func row(_ name: LocalizedStringKey, _ value: String) -> some View {
        GridRow {
            Text(name).foregroundStyle(.secondary)
            Text(value).monospacedDigit().frame(maxWidth: .infinity, alignment: .trailing)
        }
    }
}

private struct TranscriptView: View {
    let transcript: Transcript
    let isRecording: Bool
    let isJustMe: Bool
    let cleaning: Cleaning?
    /// The first words have no Speaker yet, so they show with the first one.
    private var shownLines: [Line] {
        guard transcript.lines.isEmpty, !transcript.pending.isEmpty else { return transcript.lines }
        return [Line(id: 0, speaker: 0, start: 0, end: 0, text: "")]
    }

    /// The newest words show with whoever spoke last, until it's clear whose they are.
    private func text(of line: Line) -> Text {
        let text = cleaning?.text(of: line) ?? line.text
        guard line.id == shownLines.last?.id, !transcript.pending.isEmpty else { return Text(text) }
        let pending = Text(transcript.pending).foregroundStyle(.secondary)
        return text.isEmpty ? pending : Text("\(Text(text)) \(pending)")
    }

    private static let colors: [Color] = [.blue, .orange, .green, .purple, .pink, .teal, .brown, .indigo]

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 16) {
                ForEach(shownLines) { line in
                    VStack(alignment: .leading, spacing: 2) {
                        if !isJustMe {
                            Text("Speaker \(line.speaker + 1)")
                                .font(.subheadline.bold())
                                .foregroundStyle(Self.colors[line.speaker % Self.colors.count])
                        }
                        text(of: line).textSelection(.enabled)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .defaultScrollAnchor(isRecording ? .bottom : .top)
        .overlay {
            if isRecording, transcript.lines.isEmpty, transcript.pending.isEmpty {
                ContentUnavailableView("Listening", systemImage: "waveform")
            }
        }
    }
}
