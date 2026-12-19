import Foundation

/// Centralised build & runtime environment configuration so conditional
/// compilation never leaks into views or services.
enum BuildEnvironment {
    static let productionServerURL = "https://net.robonen.ru/mayday"

    static var isSandbox: Bool {
        #if DEBUG
        true
        #else
        false
        #endif
    }

    static var environmentLabel: String {
        isSandbox ? "Sandbox" : "Production"
    }

    static var defaultServerURL: String {
        #if targetEnvironment(simulator)
        "http://127.0.0.1:9588"
        #else
        productionServerURL
        #endif
    }

    static var launchOverrideURL: String? {
        #if DEBUG
        let value = ProcessInfo.processInfo.environment["MAYDAY_DEV_URL"] ?? ""
        return value.isEmpty ? nil : value
        #else
        nil
        #endif
    }

    static var launchOverrideToken: String? {
        #if DEBUG
        let value = ProcessInfo.processInfo.environment["MAYDAY_DEV_TOKEN"] ?? ""
        return value.isEmpty ? nil : value
        #else
        nil
        #endif
    }
}

/// Wire-format identifiers for the `platform` field on `mayday-server`'s
/// `/api/v1/devices` endpoint.
enum DevicePlatform {
    static let ios = "ios"
    static let iosLiveActivityStart = "ios-liveactivity"
    static var isSandbox: Bool { BuildEnvironment.isSandbox }

    static func iosLiveActivityUpdate(alertId: String) -> String {
        "ios-liveactivity-\(alertId)"
    }
}

enum DeviceTokenFormatter {
    static func hex(_ data: Data) -> String {
        data.map { String(format: "%02.2hhx", $0) }.joined()
    }
}
