import Foundation

/// The links that other apps open Steno with. Any website can do that too, so nothing in them is trusted.
public enum Link: Equatable {
    /// From the microphone button in Obsidian.
    case memo(id: String)
    /// Obsidian has saved a Memo.
    case delivered(id: String)

    public init?(_ url: URL) {
        guard url.scheme == "steno", let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
            let id = parts.queryItems?.first(where: { $0.name == "id" })?.value,
            id.wholeMatch(of: /[A-Za-z0-9-]{1,64}/) != nil
        else { return nil }
        switch parts.host {
        case "memo": self = .memo(id: id)
        case "delivered": self = .delivered(id: id)
        default: return nil
        }
    }
}


extension Memo {
    /// Brings this Memo to the Obsidian plugin, which opens `x-success` once it is saved. `nil` when it doesn't go there.
    public var link: URL? {
        let to: String? =
            switch place {
            case .newNote: "new"
            case .dailyNote: "daily"
            case .cursor: "cursor"
            case .elsewhere: nil
            }
        guard let to else { return nil }
        let values = [("id", id), ("to", to), ("text", cleaned), ("x-success", "steno://delivered?id=\(id)")]
        let query = values.map { "\($0)=\($1.addingPercentEncoding(withAllowedCharacters: .plain) ?? "")" }
        return URL(string: "obsidian://steno?" + query.joined(separator: "&"))
    }
}

extension CharacterSet {
    /// The only characters that mean nothing in any part of a link.
    fileprivate static let plain = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
}
