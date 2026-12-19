import Foundation
import Security

final class KeychainService: Sendable {
    static let shared = KeychainService()

    private let serverURLKey = "mayday.server_url"
    private let apiTokenKey = "mayday.api_token"

    private init() {}

    func saveCredentials(serverURL: String, apiToken: String) throws {
        let normalizedURL = Self.normalizeServerURL(serverURL)
        try save(normalizedURL, forKey: serverURLKey)
        try save(apiToken.trimmingCharacters(in: .whitespacesAndNewlines), forKey: apiTokenKey)
    }

    func loadServerURL() -> String {
        load(forKey: serverURLKey) ?? BuildEnvironment.defaultServerURL
    }

    func loadAPIToken() -> String? {
        guard let token = load(forKey: apiTokenKey)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !token.isEmpty else {
            return nil
        }
        return token
    }

    func clearCredentials() {
        delete(forKey: apiTokenKey)
    }

    static func normalizeServerURL(_ raw: String) -> String {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while trimmed.hasSuffix("/") {
            trimmed.removeLast()
        }
        if !trimmed.isEmpty && !trimmed.contains("://") {
            trimmed = "https://" + trimmed
        }
        return trimmed
    }

    private func save(_ value: String, forKey key: String) throws {
        let data = Data(value.utf8)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrAccount as String: key,
            kSecValueData as String: data
        ]
        SecItemDelete(query as CFDictionary)
        let status = SecItemAdd(query as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw KeychainError.saveFailed(status)
        }
    }

    private func load(forKey key: String) -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrAccount as String: key,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess,
              let data = result as? Data,
              let string = String(data: data, encoding: .utf8) else { return nil }
        return string
    }

    private func delete(forKey key: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrAccount as String: key
        ]
        SecItemDelete(query as CFDictionary)
    }
}

enum KeychainError: Error {
    case saveFailed(OSStatus)
}
