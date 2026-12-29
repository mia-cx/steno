import ActivityKit
import StenoKit
import UIKit

/// What Steno asks of iOS: links to other apps, the Live Activity, and time to finish.
@MainActor
final class SystemPhone: Phone {
    private var activity: Activity<RecordingAttributes>?

    var isOpen: Bool { UIApplication.shared.applicationState == .active }

    func open(_ link: URL) async -> Bool { await UIApplication.shared.open(link) }

    func show(_ status: Status?) async {
        guard let status else {
            await activity?.end(nil, dismissalPolicy: .immediate)
            activity = nil
            return
        }
        let content = ActivityContent(state: status, staleDate: nil)
        if let activity, activity.activityState == .active {
            await activity.update(content)
        } else {
            activity = try? Activity.request(attributes: RecordingAttributes(), content: content)
        }
    }

    func clear() async {
        for old in Activity<RecordingAttributes>.activities where old.id != activity?.id {
            await old.end(nil, dismissalPolicy: .immediate)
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
