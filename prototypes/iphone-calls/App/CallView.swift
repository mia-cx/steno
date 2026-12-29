import CallCore
import SwiftUI

struct CallView: View {
    @Bindable var recorder: Recorder

    var body: some View {
        NavigationStack {
            TranscriptView(transcript: recorder.transcript, isRecording: recorder.phase == .recording)
                .navigationTitle("Steno")
                .toolbar {
                    if case .ready = recorder.phase { languageMenu }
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

    @ViewBuilder private var controls: some View {
        switch recorder.phase {
        case .needsModels:
            wideButton("Download models (0.7 GB)") { await recorder.load() }
        case .downloading(let fraction):
            ProgressView("Downloading models", value: fraction)
        case .preparing(let since):
            HStack {
                ProgressView()
                Text("Preparing models")
                Spacer()
                Text(since, style: .timer).monospacedDigit().foregroundStyle(.secondary)
            }
        case .ready:
            VStack(spacing: 12) {
                if let result = recorder.result { ResultView(result: result) }
                Toggle("Just me", isOn: $recorder.isJustMe)
                wideButton("Start recording") { await recorder.start() }
            }
        case .starting:
            ProgressView()
        case .recording:
            VStack(spacing: 12) {
                HStack {
                    Text(recorder.startedAt, style: .timer).monospacedDigit()
                    Spacer()
                    Text("\(Int(recorder.lag.rounded())) s behind").foregroundStyle(.secondary)
                }
                wideButton("Stop recording", role: .destructive) { await recorder.stop() }
            }
        case .finishing:
            ProgressView("Finishing")
        case .failed(let message):
            VStack(spacing: 12) {
                Text(message).frame(maxWidth: .infinity, alignment: .leading)
                wideButton("Try again") { await recorder.load() }
            }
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
    private static let colors: [Color] = [.blue, .orange, .green, .purple, .pink, .teal, .brown, .indigo]

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 16) {
                ForEach(transcript.lines) { line in
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Speaker \(line.speaker + 1)")
                            .font(.subheadline.bold())
                            .foregroundStyle(Self.colors[line.speaker % Self.colors.count])
                        Text(line.text).textSelection(.enabled)
                    }
                }
                if !transcript.pending.isEmpty { Text(transcript.pending).foregroundStyle(.secondary) }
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
