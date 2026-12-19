import Foundation
import SwiftUI
import UserNotifications

enum FeedPhase: Equatable {
    case loading
    case loaded
    case failed(String)
}

enum HistoryPagination: Equatable {
    case hasMore
    case loadingMore
    case exhausted
}

enum TriageState: Equatable {
    case idle
    case working
    case failed(String)

    var isWorking: Bool { self == .working }

    var errorMessage: String? {
        if case .failed(let message) = self { return message }
        return nil
    }
}

@Observable
@MainActor
final class NotificationsViewModel {
    var phase: FeedPhase = .loading
    var pagination: HistoryPagination = .exhausted
    var triage: TriageState = .idle

    var activeAlerts: [AlertIncident] = []
    var historyAlerts: [AlertIncident] = []
    var sites: [String] = []
    var selectedSite: String?
    var grafanaURL = "https://monitoring.robonen.ru"
    var alertmanagerReachable = true
    var watcher: WatcherStatus?

    private let service = NotificationsAPIService.shared
    private let historyLimit = 50
    private var pollingTask: Task<Void, Never>?
    private var pushObserverTask: Task<Void, Never>?

    var firingAlerts: [AlertIncident] {
        activeAlerts.filter { $0.state == .firing }
    }

    var suppressedAlerts: [AlertIncident] {
        activeAlerts.filter { $0.state == .suppressed }
    }

    var isEmpty: Bool {
        activeAlerts.isEmpty && historyAlerts.isEmpty
    }

    func incident(withId id: String) -> AlertIncident? {
        activeAlerts.first { $0.id == id } ?? historyAlerts.first { $0.id == id }
    }

    func selectSite(_ site: String?) async {
        guard selectedSite != site else { return }
        selectedSite = site
        await load()
    }

    func load() async {
        if phase != .loaded {
            phase = .loading
        }
        do {
            let feed = try await service.getAlerts(limit: historyLimit, offset: 0, site: selectedSite)
            activeAlerts = feed.active
            historyAlerts = feed.history
            pagination = feed.hasMoreHistory ? .hasMore : .exhausted
            sites = feed.sites
            grafanaURL = feed.grafanaUrl
            alertmanagerReachable = feed.alertmanagerReachable
            watcher = feed.watcher
            phase = .loaded
            updateBadge()

            // Only reconcile local Live Activities when viewing all sites so a
            // filtered site view does not dismiss activities for another site.
            if selectedSite == nil {
                let activeIds = Set(activeAlerts.filter { $0.state == .firing }.map(\.id))
                await LiveActivityRegistrationService.shared.reconcile(activeAlertIds: activeIds)
            }
        } catch {
            if phase != .loaded {
                phase = .failed(error.localizedDescription)
            }
        }
    }

    func loadMoreHistory() async {
        guard pagination == .hasMore else { return }
        pagination = .loadingMore
        do {
            let feed = try await service.getAlerts(
                limit: historyLimit,
                offset: historyAlerts.count,
                site: selectedSite
            )
            let existingIds = Set(historyAlerts.map(\.id))
            let fresh = feed.history.filter { !existingIds.contains($0.id) }
            historyAlerts.append(contentsOf: fresh)
            pagination = feed.hasMoreHistory ? .hasMore : .exhausted
        } catch {
            pagination = .hasMore
        }
    }

    func silence(
        _ incident: AlertIncident,
        durationSeconds: Int,
        scopeToInstance: Bool = true,
        comment: String? = nil
    ) async -> Bool {
        triage = .working
        do {
            let matchers = incident.defaultSilenceMatchers(scopeToInstance: scopeToInstance)
            _ = try await service.createSilence(
                matchers: matchers,
                durationSeconds: durationSeconds,
                comment: comment
            )
            triage = .idle
            await load()
            return true
        } catch {
            triage = .failed(error.localizedDescription)
            return false
        }
    }

    func unsilence(_ incident: AlertIncident) async -> Bool {
        guard !incident.silencedBy.isEmpty else { return false }
        triage = .working
        do {
            for silenceId in incident.silencedBy {
                try await service.deleteSilence(id: silenceId)
            }
            triage = .idle
            await load()
            return true
        } catch {
            triage = .failed(error.localizedDescription)
            return false
        }
    }

    func startPolling() {
        if pollingTask == nil {
            pollingTask = Task {
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(20))
                    guard !Task.isCancelled else { break }
                    await load()
                }
            }
        }
        if pushObserverTask == nil {
            pushObserverTask = Task {
                for await _ in NotificationCenter.default.notifications(named: .maydayRemoteAlertArrived) {
                    guard !Task.isCancelled else { break }
                    await load()
                }
            }
        }
    }

    func stopPolling() {
        pollingTask?.cancel()
        pollingTask = nil
        pushObserverTask?.cancel()
        pushObserverTask = nil
    }

    private func updateBadge() {
        UNUserNotificationCenter.current().setBadgeCount(firingAlerts.count)
    }
}
