import ActivityKit
import StenoKit
import UIKit

/// What Steno asks of iOS: links to other apps, the Live Activity, and time to finish.
@MainActor
final class SystemPhone: Phone {
    /// The Live Activity that shows now.
    private var shown: String?

    var isOpen: Bool { UIApplication.shared.applicationState == .active }

    func open(_ link: URL) async -> Bool { await UIApplication.shared.open(link) }

    func show(_ status: Status?) async {
        if let shown {
            await Self.change(status) { $0 == shown }
            if status == nil { self.shown = nil }
        } else if let status {
            shown = try? Activity.request(attributes: RecordingAttributes(), content: .init(state: status, staleDate: nil)).id
        }
    }

    /// Takes away what an earlier run of the app still shows, after iOS ended it.
    func clear() async { await Self.change(nil) { [shown] in $0 != shown } }

    @concurrent private static func change(_ status: Status?, where isMeant: @Sendable (String) -> Bool) async {
        for activity in Activity<RecordingAttributes>.activities where isMeant(activity.id) {
            if let status {
                await activity.update(.init(state: status, staleDate: nil))
            } else {
                await activity.end(nil, dismissalPolicy: .immediate)
            }
        }
    }

    func finishInBackground(_ work: @escaping @MainActor () async -> Void) {
        var more = UIBackgroundTaskIdentifier.invalid
        func end() {
            UIApplication.shared.endBackgroundTask(more)
            more = .invalid
        }
        // When the time is up iOS pauses the app. The rest follows when it is opened, also when it was ended meanwhile.
        more = UIApplication.shared.beginBackgroundTask { MainActor.assumeIsolated { end() } }
        Task {
            await work()
            end()
        }
    }
}
