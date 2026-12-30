import Foundation

/// What the Lock Screen and the Dynamic Island show.
public struct Status: Codable, Hashable, Sendable {
    public enum Phase: String, Codable, Sendable {
        case recording, paused, writing
        /// Steno has to be opened for the rest: to bring a Memo to Obsidian, or to go on after iOS paused it.
        case waiting
    }

    public var isMemo: Bool
    public var startedAt: Date
    public var phase: Phase

    public init(isMemo: Bool, startedAt: Date, phase: Phase) {
        (self.isMemo, self.startedAt, self.phase) = (isMemo, startedAt, phase)
    }
}
