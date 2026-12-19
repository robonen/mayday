import Foundation
import SwiftUI

enum SilencesLoadState: Equatable {
    case loading
    case loaded
    case failed(String)
}

enum DiagnosticFeedback: Equatable {
    case idle
    case running
    case succeeded(String)
    case failed(String)

    var isRunning: Bool { self == .running }
}

@Observable
@MainActor
final class SettingsViewModel {
    var silencesState: SilencesLoadState = .loading
    var silences: [AlertSilence] = []
    var status: ServerStatus?
    var diagnostic: DiagnosticFeedback = .idle

    private let service = NotificationsAPIService.shared

    func loadAll() async {
        async let statusLoad: () = loadStatus()
        async let silencesLoad: () = loadSilences()
        _ = await (statusLoad, silencesLoad)
    }

    func loadStatus() async {
        do {
            status = try await service.getStatus()
        } catch {
            // Leave previous cached status if transient
        }
    }

    func loadSilences() async {
        if silences.isEmpty {
            silencesState = .loading
        }
        do {
            silences = try await service.listSilences()
            silencesState = .loaded
        } catch {
            if silences.isEmpty {
                silencesState = .failed(error.localizedDescription)
            }
        }
    }

    func expireSilence(_ silence: AlertSilence) async {
        do {
            try await service.deleteSilence(id: silence.id)
            silences.removeAll { $0.id == silence.id }
        } catch {
            silencesState = .failed(error.localizedDescription)
        }
    }

    func fireTestAlert() async {
        diagnostic = .running
        do {
            _ = try await service.triggerTestAlert(action: "fire", severity: "critical")
            diagnostic = .succeeded(String(localized: "test_alert_fired_message"))
            NotificationCenter.default.post(name: .maydayRemoteAlertArrived, object: nil)
            await loadStatus()
        } catch {
            diagnostic = .failed(error.localizedDescription)
        }
    }

    func resolveTestAlert() async {
        diagnostic = .running
        do {
            let resolved = try await service.triggerTestAlert(action: "resolve", severity: "critical")
            // Immediately end any matching local Live Activity on-device as well,
            // so Lock Screen and Dynamic Island clear instantaneously even if the
            // per-activity APNs token had not finished uploading yet.
            if let resolved {
                await LiveActivityRegistrationService.shared.endActivity(alertId: resolved.id)
            } else {
                await LiveActivityRegistrationService.shared.reconcile(activeAlertIds: [])
            }
            diagnostic = .succeeded(String(localized: "test_alert_resolved_message"))
            NotificationCenter.default.post(name: .maydayRemoteAlertArrived, object: nil)
            await loadStatus()
        } catch {
            diagnostic = .failed(error.localizedDescription)
        }
    }

    func clearLocalLiveActivities() async {
        await LiveActivityRegistrationService.shared.endAllActivities()
        diagnostic = .succeeded(String(localized: "local_activities_cleared_message"))
    }
}
