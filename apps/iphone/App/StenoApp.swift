import AppIntents
import Screens
import Speech
import StenoKit
import SwiftUI

@main
struct StenoApp: App {
    @State private var launch = Launch()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Group {
                switch launch.state {
                case .open(let desk): HomeScreen(desk: desk)
                case .failed(let problem): LaunchProblem(problem: problem) { launch.open() }
                }
            }
            .onOpenURL { url in
                guard let desk = launch.desk, let link = Link(url) else { return }
                Task { await desk.open(link) }
            }
        }
        .onChange(of: phase, initial: true) {
            guard let desk = launch.desk else { return phase == .active ? launch.open() : () }
            Task {
                switch phase {
                case .active: await desk.opened()
                case .background: await desk.closed()
                default: break
                }
            }
        }
    }
}

/// Opens the store and joins the parts. iOS can also start the app in the background for a button, without any screen.
@MainActor @Observable
final class Launch {
    enum State {
        case open(Desk)
        case failed(StenoError?)
    }

    private(set) var state = State.failed(nil)
    private let phone = SystemPhone()

    var desk: Desk? { if case .open(let desk) = state { desk } else { nil } }

    init() {
        open()
        Buttons.recordMemo = { [weak self] in try await self?.press(isMemo: true) ?? .stay }
        Buttons.recordCall = { [weak self] in try await self?.press(isMemo: false) ?? .stay }
        Buttons.stop = { [weak self] in await self?.desk?.stop() }
        Buttons.memoText = { [weak self] in
            guard let desk = try self?.readyDesk() else { return nil }
            if desk.isRecording {
                await desk.stop()
                return await desk.textOfLastMemo()
            }
            try await desk.startMemo(to: .elsewhere)
            return nil
        }
    }

    func open() {
        guard desk == nil else { return }
        let support = URL.applicationSupportDirectory
        do {
            let steno = try Steno.open(folder: support.appending(path: "Steno").path, keys: Keychain())
            let desk = Desk(
                steno: steno, microphone: PhoneMicrophone(), speech: CoreMLModels(folder: support.appending(path: "Models")),
                cleaner: AppleModel(), phone: phone)
            state = .open(desk)
            Task {
                // What an earlier run of the app still shows, after iOS ended it.
                await phone.clear()
                await desk.begin()
            }
        } catch {
            state = .failed(error as? StenoError)
        }
    }

    /// The Keychain is closed until the phone is unlocked for the first time, so a button tries again.
    private func readyDesk() throws -> Desk {
        open()
        guard let desk else { throw CantRecord.locked }
        return desk
    }

    private func press(isMemo: Bool) async throws -> Buttons.AfterPress {
        let desk = try readyDesk()
        if desk.isRecording {
            let goesToObsidian = try desk.session?.isMemo == true && desk.steno.place() != .elsewhere
            await desk.stop()
            return goesToObsidian ? .openSteno : .stay
        }
        do {
            if isMemo { try await desk.startMemo() } else { try await desk.startCall() }
        } catch is MicrophoneNotAllowed {
            throw CantRecord.notAllowed
        }
        return .stay
    }
}

/// What iOS says when a button can't do its work.
enum CantRecord: Error, CustomLocalizedStringResourceConvertible {
    case locked, notAllowed

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .locked: "Unlock your iPhone once, and try again."
        case .notAllowed: "Open Steno and record there once, to allow the microphone."
        }
    }
}
