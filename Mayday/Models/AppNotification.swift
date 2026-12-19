import Foundation

enum IncidentEffectiveState: String, Codable, Sendable, Hashable {
    case firing
    case suppressed
    case resolved
}

struct AlertIncident: Codable, Identifiable, Sendable, Hashable {
    let id: String
    let fingerprint: String
    let alertname: String
    let site: String?
    let instance: String?
    let severity: String
    let state: IncidentEffectiveState
    let summary: String
    let description: String?
    let value: String?
    let labels: [String: String]
    let annotations: [String: String]
    let generatorUrl: String?
    let silencedBy: [String]
    let inhibitedBy: [String]
    let startsAt: Date
    let endsAt: Date?
    let updatedAt: Date

    enum CodingKeys: String, CodingKey {
        case id, fingerprint, alertname, site, instance, severity, state
        case summary, description, value, labels, annotations
        case generatorUrl = "generator_url"
        case silencedBy = "silenced_by"
        case inhibitedBy = "inhibited_by"
        case startsAt = "starts_at"
        case endsAt = "ends_at"
        case updatedAt = "updated_at"
    }

    var isSilenced: Bool { !silencedBy.isEmpty }
    var isInhibited: Bool { !inhibitedBy.isEmpty }

    var subtitle: String {
        switch (site, instance) {
        case let (s?, i?) where s != i:
            return "\(s) · \(i)"
        case let (s?, _):
            return s
        case let (nil, i?):
            return i
        case (nil, nil):
            return labels["job"] ?? "monitoring"
        }
    }

    /// Labels worth showing in the detail grid (excluding redundant internal ones).
    var displayLabels: [String: String] {
        labels.filter { key, value in
            !value.isEmpty && key != "alertname"
        }
    }

    var durationInterval: TimeInterval {
        let end = endsAt ?? Date()
        return max(0, end.timeIntervalSince(startsAt))
    }

    /// Builds default Alertmanager matchers to silence this specific alert occurrence.
    func defaultSilenceMatchers(scopeToInstance: Bool) -> [SilenceMatcher] {
        var result = [
            SilenceMatcher(name: "alertname", value: alertname, isRegex: false, isEqual: true)
        ]
        if let site, !site.isEmpty {
            result.append(SilenceMatcher(name: "site", value: site, isRegex: false, isEqual: true))
        }
        if scopeToInstance, let instance = labels["instance"], !instance.isEmpty {
            result.append(SilenceMatcher(name: "instance", value: instance, isRegex: false, isEqual: true))
        }
        return result
    }
}

enum WatcherStateKind: String, Codable, Sendable, Hashable {
    case ok
    case silent
    case monitoringDown = "monitoring_down"
    case unreachable

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = WatcherStateKind(rawValue: raw) ?? .ok
    }
}

struct WatcherStatus: Codable, Sendable, Hashable {
    let state: WatcherStateKind
    let since: Date
    let heartbeatAgeSeconds: Int?
    let updatedAt: Date

    enum CodingKeys: String, CodingKey {
        case state, since
        case heartbeatAgeSeconds = "heartbeat_age_seconds"
        case updatedAt = "updated_at"
    }
}

struct AlertsFeed: Decodable, Sendable {
    let active: [AlertIncident]
    let history: [AlertIncident]
    let hasMoreHistory: Bool
    let sites: [String]
    let grafanaUrl: String
    let alertmanagerReachable: Bool
    let watcher: WatcherStatus

    enum CodingKeys: String, CodingKey {
        case active, history, sites, watcher
        case hasMoreHistory = "has_more_history"
        case grafanaUrl = "grafana_url"
        case alertmanagerReachable = "alertmanager_reachable"
    }
}

struct ServerStatus: Decodable, Sendable {
    struct Counts: Decodable, Sendable {
        let active: Int
        let resolved: Int
        let devices: Int
    }

    let version: String
    let apnsConfigured: Bool
    let alertmanagerConfigured: Bool
    let alertmanagerReachable: Bool
    let grafanaUrl: String
    let watcher: WatcherStatus
    let counts: Counts

    enum CodingKeys: String, CodingKey {
        case version, watcher, counts
        case apnsConfigured = "apns_configured"
        case alertmanagerConfigured = "alertmanager_configured"
        case alertmanagerReachable = "alertmanager_reachable"
        case grafanaUrl = "grafana_url"
    }
}

struct SilenceMatcher: Codable, Sendable, Hashable {
    let name: String
    let value: String
    let isRegex: Bool
    let isEqual: Bool

    enum CodingKeys: String, CodingKey {
        case name, value
        case isRegex = "is_regex"
        case isEqual = "is_equal"
    }

    var formatted: String {
        let op: String
        switch (isEqual, isRegex) {
        case (true, false): op = "="
        case (true, true): op = "=~"
        case (false, false): op = "!="
        case (false, true): op = "!~"
        }
        return "\(name)\(op)\"\(value)\""
    }
}

struct AlertSilence: Codable, Identifiable, Sendable, Hashable {
    let id: String
    let state: String
    let matchers: [SilenceMatcher]
    let startsAt: Date
    let endsAt: Date
    let createdBy: String
    let comment: String

    enum CodingKeys: String, CodingKey {
        case id, state, matchers, comment
        case startsAt = "starts_at"
        case endsAt = "ends_at"
        case createdBy = "created_by"
    }
}

struct CreatedSilenceResponse: Decodable, Sendable {
    let silenceId: String

    enum CodingKeys: String, CodingKey {
        case silenceId = "silence_id"
    }
}

struct DeviceToken: Codable, Identifiable, Sendable {
    let id: UUID
    let platform: String
    let token: String
    let sandbox: Bool
    let createdAt: Date

    enum CodingKeys: String, CodingKey {
        case id, platform, token, sandbox
        case createdAt = "created_at"
    }
}

struct EmptyResponse: Decodable, Sendable {}
