import Foundation

/// What the Lock Screen and the Dynamic Island show.
public struct Status: Codable, Hashable, Sendable {
    public enum Phase: String, Codable, Sendable {
        case recording, paused, writing
        /// A Memo is ready for Obsidian, and Steno has to be opened to bring it there.
        case ready
    }

    public var isMemo: Bool
    public var startedAt: Date
    public var phase: Phase

    public init(isMemo: Bool, startedAt: Date, phase: Phase) {
        (self.isMemo, self.startedAt, self.phase) = (isMemo, startedAt, phase)
    }
}
