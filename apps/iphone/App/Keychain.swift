import Foundation
import Security
import StenoKit

/// Keeps the key of the store. It is readable while the phone is locked, because a recording can start then, but not before
/// the first unlock. An encrypted backup takes it along to a new iPhone, or everything in that backup would be lost.
final class Keychain: KeyStore {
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
}
