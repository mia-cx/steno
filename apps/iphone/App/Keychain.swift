import Foundation
import Security
import StenoKit

/// Keeps the key of the store. It is readable while the phone is locked, because a recording can start then, but not before
/// the first unlock. An encrypted backup takes it along to a new iPhone, or everything in that backup would be lost.
final class Keychain: KeyStore, Permissions {
    private static let obsidian = "Obsidian vaults"

    private func item(_ name: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "Steno", kSecAttrAccount: name]
    }

    func read(name: String) throws(KeyError) -> Data {
        var result: CFTypeRef?
        let query = item(name).merging([kSecReturnData: true]) { $1 }
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { throw .Missing }
        guard status == errSecSuccess, let key = result as? Data else { throw .Locked(status: status) }
        return key
    }

    func write(name: String, key: Data) throws(KeyError) {
        let values: [CFString: Any] = [kSecValueData: key, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlock]
        let status = SecItemAdd(item(name).merging(values) { $1 } as CFDictionary, nil)
        guard status == errSecSuccess else { throw .Locked(status: status) }
    }

    func allowedKeys() -> Set<String> {
        guard let data = try? read(name: Self.obsidian) else { return [] }
        return (try? JSONDecoder().decode(Set<String>.self, from: data)) ?? []
    }

    /// Unlike the key of the store, these can be replaced. They stay on this iPhone, because the vaults' own copies do too.
    func allow(_ keys: Set<String>) throws {
        let removed = SecItemDelete(item(Self.obsidian) as CFDictionary)
        guard removed == errSecSuccess || removed == errSecItemNotFound else { throw KeyError.Locked(status: removed) }
        if keys.isEmpty { return }
        let values: [CFString: Any] = [
            kSecValueData: try JSONEncoder().encode(keys), kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        ]
        let added = SecItemAdd(item(Self.obsidian).merging(values) { $1 } as CFDictionary, nil)
        guard added == errSecSuccess else { throw KeyError.Locked(status: added) }
    }
}
