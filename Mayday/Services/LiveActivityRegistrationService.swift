import Foundation
import ActivityKit

/// Observes Push-to-Start and per-activity tokens for `AlertAttributes`,
/// registers them with `mayday-server`, and reconciles local `ActivityKit`
/// instances so resolved alerts disappear immediately from Lock Screen and
/// Dynamic Island.
@MainActor
final class LiveActivityRegistrationService {
    static let shared = LiveActivityRegistrationService()

    private var startTokenObserver: Task<Void, Never>?
    private var activityObserver: Task<Void, Never>?
    private var perActivityObservers: [String: Task<Void, Never>] = [:]
    private var perActivityTokens: [String: String] = [:]
    private(set) var lastRegisteredStartToken: String?

    private init() {}

    var activeLocalCount: Int {
        Activity<AlertAttributes>.activities.filter {
            $0.activityState == .active || $0.activityState == .stale
        }.count
    }

    func start() {
        guard startTokenObserver == nil else { return }

        if #available(iOS 17.2, *) {
            // Register existing pushToStartToken immediately if iOS already minted it
            // before our async stream observer attached.
            if let existingData = Activity<AlertAttributes>.pushToStartToken {
                let token = DeviceTokenFormatter.hex(existingData)
                Task { [weak self] in
                    await self?.registerStartToken(token)
                }
            }

            startTokenObserver = Task { [weak self] in
                for await tokenData in Activity<AlertAttributes>.pushToStartTokenUpdates {
                    let token = DeviceTokenFormatter.hex(tokenData)
                    await self?.registerStartToken(token)
                }
            }
        }

        activityObserver = Task { [weak self] in
            for await activity in Activity<AlertAttributes>.activityUpdates {
                self?.trackActivity(activity)
            }
        }

        for activity in Activity<AlertAttributes>.activities {
            trackActivity(activity)
        }
    }

    func stop() async {
        startTokenObserver?.cancel()
        startTokenObserver = nil
        activityObserver?.cancel()
        activityObserver = nil
        perActivityObservers.values.forEach { $0.cancel() }
        perActivityObservers.removeAll()
        perActivityTokens.removeAll()

        if let token = lastRegisteredStartToken {
            lastRegisteredStartToken = nil
            await Self.unregister(token: token)
        }
    }

    /// Ends any locally running Live Activity whose `alertId` is no longer in
    /// `activeAlertIds`, dismissing it from both Dynamic Island and Lock Screen.
    func reconcile(activeAlertIds: Set<String>) async {
        await Self.endMatching { !activeAlertIds.contains($0) }
    }

    /// Ends a specific Live Activity by `alertId` immediately on-device.
    func endActivity(alertId: String) async {
        await Self.endMatching { $0 == alertId }
    }

    /// Force-ends all running Live Activities for this app on the device.
    func endAllActivities() async {
        await Self.endMatching { _ in true }
    }

    /// Runs outside `@MainActor` so `Activity` instances fetched from
    /// `Activity<AlertAttributes>.activities` stay inside the concurrent region
    /// where `activity.end(_:dismissalPolicy:)` executes (Swift 6 region isolation).
    nonisolated private static func endMatching(
        _ predicate: @Sendable (String) -> Bool
    ) async {
        for activity in Activity<AlertAttributes>.activities {
            guard activity.activityState == .active || activity.activityState == .stale else {
                continue
            }
            guard predicate(activity.attributes.alertId) else { continue }
            let current = activity.content.state
            let resolvedState = AlertAttributes.ContentState(
                title: current.title,
                value: current.value,
                status: .resolved,
                startedAt: current.startedAt,
                updatedAt: Date()
            )
            let content = ActivityContent(state: resolvedState, staleDate: nil)
            await activity.end(content, dismissalPolicy: .immediate)
        }
    }

    private func trackActivity(_ activity: Activity<AlertAttributes>) {
        let alertId = activity.attributes.alertId
        guard perActivityObservers[alertId] == nil else { return }

        // If iOS already populated `pushToken` by the time `activityUpdates`
        // yielded this activity, register it right away; `pushTokenUpdates`
        // only emits *subsequent* rotations and would miss an already-set token.
        if let initialData = activity.pushToken {
            let initialToken = DeviceTokenFormatter.hex(initialData)
            Task { [weak self] in
                await self?.registerActivityToken(initialToken, alertId: alertId)
            }
        }

        perActivityObservers[alertId] = Task { [weak self] in
            let tokenTask = Task { [weak self] in
                for await tokenData in activity.pushTokenUpdates {
                    let token = DeviceTokenFormatter.hex(tokenData)
                    await self?.registerActivityToken(token, alertId: alertId)
                }
            }

            for await state in activity.activityStateUpdates {
                if state == .ended || state == .dismissed {
                    break
                }
            }

            tokenTask.cancel()
            await self?.cleanupEndedActivity(alertId: alertId)
        }
    }

    private func cleanupEndedActivity(alertId: String) async {
        let token = perActivityTokens.removeValue(forKey: alertId)
        perActivityObservers[alertId] = nil
        if let token {
            await Self.unregister(token: token)
        }
    }

    private func registerStartToken(_ token: String) async {
        guard token != lastRegisteredStartToken else { return }
        do {
            _ = try await NotificationsAPIService.shared.registerDevice(
                token: token,
                platform: DevicePlatform.iosLiveActivityStart,
                sandbox: DevicePlatform.isSandbox
            )
            lastRegisteredStartToken = token
        } catch {
            // Transient — next token update or app foreground will retry.
        }
    }

    private func registerActivityToken(_ token: String, alertId: String) async {
        guard perActivityTokens[alertId] != token else { return }
        do {
            _ = try await NotificationsAPIService.shared.registerDevice(
                token: token,
                platform: DevicePlatform.iosLiveActivityUpdate(alertId: alertId),
                sandbox: DevicePlatform.isSandbox
            )
            perActivityTokens[alertId] = token
        } catch {
            // Transient — next token update will retry.
        }
    }

    private static func unregister(token: String) async {
        try? await NotificationsAPIService.shared.unregisterDeviceByToken(token: token)
    }
}
