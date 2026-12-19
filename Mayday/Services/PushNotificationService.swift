import Foundation
import UserNotifications
import UIKit

extension Notification.Name {
    static let maydayRemoteAlertArrived = Notification.Name("mayday.remoteAlertArrived")
}

@MainActor
final class PushNotificationService: NSObject, UNUserNotificationCenterDelegate {
    static let shared = PushNotificationService()

    private(set) var lastDeviceToken: String?

    override private init() {
        super.init()
        UNUserNotificationCenter.current().delegate = self
    }

    func requestPermission() async -> Bool {
        do {
            return try await UNUserNotificationCenter.current()
                .requestAuthorization(options: [.alert, .badge, .sound])
        } catch {
            return false
        }
    }

    func registerForRemoteNotifications() {
        UIApplication.shared.registerForRemoteNotifications()
        if let token = lastDeviceToken {
            Task {
                _ = try? await NotificationsAPIService.shared.registerDevice(
                    token: token,
                    platform: DevicePlatform.ios,
                    sandbox: DevicePlatform.isSandbox
                )
            }
        }
    }

    func unregisterCurrentToken() async {
        guard let token = lastDeviceToken else { return }
        try? await NotificationsAPIService.shared.unregisterDeviceByToken(token: token)
    }

    func handleDeviceToken(_ tokenData: Data) {
        let token = DeviceTokenFormatter.hex(tokenData)
        lastDeviceToken = token
        guard KeychainService.shared.loadAPIToken() != nil else { return }
        Task {
            _ = try? await NotificationsAPIService.shared.registerDevice(
                token: token,
                platform: DevicePlatform.ios,
                sandbox: DevicePlatform.isSandbox
            )
        }
    }

    func handleRemoteNotification(_ userInfo: [AnyHashable: Any]) async {
        if let aps = userInfo["aps"] as? [String: Any],
           let badge = aps["badge"] as? Int {
            try? await UNUserNotificationCenter.current().setBadgeCount(badge)
        }
        NotificationCenter.default.post(name: .maydayRemoteAlertArrived, object: nil)
    }

    // MARK: - UNUserNotificationCenterDelegate

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        Task { @MainActor in
            NotificationCenter.default.post(name: .maydayRemoteAlertArrived, object: nil)
        }
        completionHandler([.banner, .list, .badge, .sound])
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        Task { @MainActor in
            NotificationCenter.default.post(name: .maydayRemoteAlertArrived, object: nil)
        }
        completionHandler()
    }
}
