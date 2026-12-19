import Foundation

actor NotificationsAPIService {
    static let shared = NotificationsAPIService()
    private let client = HTTPClient.shared

    private init() {}

    // MARK: - Status & Alerts

    func getStatus(serverURL: String? = nil, apiToken: String? = nil) async throws -> ServerStatus {
        try await client.request(.getStatus, overrideServerURL: serverURL, overrideToken: apiToken)
    }

    func getAlerts(limit: Int = 50, offset: Int = 0, site: String? = nil) async throws -> AlertsFeed {
        try await client.request(.getAlerts(limit: limit, offset: offset, site: site))
    }

    // MARK: - Silences

    func listSilences() async throws -> [AlertSilence] {
        try await client.request(.listSilences)
    }

    func createSilence(
        matchers: [SilenceMatcher],
        durationSeconds: Int,
        comment: String? = nil
    ) async throws -> String {
        let created: CreatedSilenceResponse = try await client.request(
            .createSilence(matchers: matchers, durationSeconds: durationSeconds, comment: comment)
        )
        return created.silenceId
    }

    func deleteSilence(id: String) async throws {
        let _: EmptyResponse = try await client.request(.deleteSilence(id: id))
    }

    // MARK: - Devices & Testing

    func registerDevice(
        token: String,
        platform: String = DevicePlatform.ios,
        sandbox: Bool = DevicePlatform.isSandbox
    ) async throws -> DeviceToken {
        try await client.request(.registerDevice(token: token, platform: platform, sandbox: sandbox))
    }

    func unregisterDeviceByToken(token: String) async throws {
        let _: EmptyResponse = try await client.request(.unregisterDeviceByToken(token: token))
    }

    func triggerTestAlert(action: String, severity: String = "critical") async throws -> AlertIncident? {
        try await client.request(.triggerTestAlert(action: action, severity: severity))
    }
}
