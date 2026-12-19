import Foundation
import SwiftUI

enum SessionState {
    case checking
    case disconnected
    case connected(ServerStatus?)
}

enum ConnectActivity: Equatable {
    case idle
    case connecting
    case disconnecting
    case failed(String)

    var isBusy: Bool {
        self == .connecting || self == .disconnecting
    }

    var errorMessage: String? {
        if case .failed(let message) = self { return message }
        return nil
    }
}

@Observable
@MainActor
final class AuthViewModel {
    var session: SessionState = .checking
    var activity: ConnectActivity = .idle
    var serverURL: String

    private let service = NotificationsAPIService.shared
    private let keychain = KeychainService.shared

    var serverStatus: ServerStatus? {
        if case .connected(let status) = session { return status }
        return nil
    }

    init() {
        serverURL = KeychainService.shared.loadServerURL()
    }

    func checkAuthStatus() async {
        serverURL = keychain.loadServerURL()
        guard keychain.loadAPIToken() != nil else {
            session = .disconnected
            return
        }

        do {
            let status = try await service.getStatus()
            session = .connected(status)
            await requestPushIfNeeded()
        } catch APIError.unauthorized {
            keychain.clearCredentials()
            session = .disconnected
        } catch {
            // Keep session active across transient offline / cellular handoffs.
            session = .connected(nil)
            await requestPushIfNeeded()
        }
    }

    func connect(serverURL rawURL: String, apiToken rawToken: String) async {
        let normalizedURL = KeychainService.normalizeServerURL(rawURL)
        let trimmedToken = rawToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedURL.isEmpty, !trimmedToken.isEmpty else { return }

        activity = .connecting
        do {
            let status = try await service.getStatus(serverURL: normalizedURL, apiToken: trimmedToken)
            try keychain.saveCredentials(serverURL: normalizedURL, apiToken: trimmedToken)
            serverURL = normalizedURL
            activity = .idle
            session = .connected(status)
            await requestPushIfNeeded()
        } catch {
            activity = .failed(error.localizedDescription)
        }
    }

    func disconnect() async {
        activity = .disconnecting
        await PushNotificationService.shared.unregisterCurrentToken()
        await LiveActivityRegistrationService.shared.stop()
        keychain.clearCredentials()
        activity = .idle
        session = .disconnected
    }

    private func requestPushIfNeeded() async {
        let granted = await PushNotificationService.shared.requestPermission()
        if granted {
            PushNotificationService.shared.registerForRemoteNotifications()
        }
        LiveActivityRegistrationService.shared.start()
    }
}
