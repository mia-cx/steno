import Foundation

/// The links that other apps open Steno with. Any website can do that too, so nothing in them is trusted.
public enum Link: Equatable {
    /// From the microphone button in Obsidian. The key says which vault it comes from. Only one that the owner allowed
    /// records, see ``Desk/open(_:)``.
    case memo(id: String, key: String?)
    /// Obsidian has saved a Memo.
    case delivered(id: String)

    public init?(_ url: URL) {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        func value(_ name: String) -> String? {
            let value = items?.first { $0.name == name }?.value
            return value?.wholeMatch(of: /[A-Za-z0-9-]{1,64}/) == nil ? nil : value
        }
        guard url.scheme == "steno", let id = value("id") else { return nil }
        switch url.host() {
        case "memo": self = .memo(id: id, key: value("key"))
        case "delivered": self = .delivered(id: id)
        default: return nil
        }
    }
}

extension Memo {
    /// Brings this Memo to the Obsidian plugin, which opens `x-success` once it is saved. `nil` when it doesn't go there.
    public var link: URL? {
        let to: String? =
            switch destination {
            case .newNote: "new"
            case .dailyNote: "daily"
            case .cursor: "cursor"
            case .otherApp: nil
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
