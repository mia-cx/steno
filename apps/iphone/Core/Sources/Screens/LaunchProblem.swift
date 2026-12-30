#if os(iOS)
import StenoKit
import SwiftUI

/// Shows instead of everything else when the store doesn't open. Nothing in it is changed then.
public struct LaunchProblem: View {
    let problem: StenoError?
    let retry: () -> Void

    public init(problem: StenoError?, retry: @escaping () -> Void) { (self.problem, self.retry) = (problem, retry) }

    public var body: some View {
        ContentUnavailableView {
            Label("Steno Can’t Open Your Memos", systemImage: "lock")
        } description: {
            switch problem {
            case .KeyMissing: Text("Their key isn’t on this iPhone. Restore the iPhone from an encrypted backup to get it back.")
            case .KeyLocked: Text("Unlock your iPhone, and try again.")
            case .DiskFull: Text("Your iPhone is full. Free some space, and try again.")
            default: Text("Restart your iPhone, and try again.")
            }
        } actions: {
            Button("Try Again", action: retry).buttonStyle(.borderedProminent)
        }
    }
}
#endif
