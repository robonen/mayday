import Foundation

enum APIError: Error, LocalizedError {
    case invalidURL
    case unauthorized
    case serverError(String)
    case networkError(Error)
    case decodingError(Error)

    var errorDescription: String? {
        switch self {
        case .invalidURL:
            return String(localized: "error_invalid_url")
        case .unauthorized:
            return String(localized: "error_invalid_credentials")
        case .serverError(let message):
            return message
        case .networkError(let error):
            return error.localizedDescription
        case .decodingError(let error):
            return error.localizedDescription
        }
    }
}

struct APIResponse<T: Decodable>: Decodable {
    let data: T
}

struct APIErrorResponse: Decodable {
    let error: String?
    let message: String?
}

enum Endpoint {
    case getStatus
    case getAlerts(limit: Int, offset: Int, site: String?)
    case listSilences
    case createSilence(matchers: [SilenceMatcher], durationSeconds: Int, comment: String?)
    case deleteSilence(id: String)
    case registerDevice(token: String, platform: String, sandbox: Bool)
    case unregisterDeviceByToken(token: String)
    case triggerTestAlert(action: String, severity: String)

    var path: String {
        switch self {
        case .getStatus:
            return "/api/v1/status"
        case .getAlerts:
            return "/api/v1/alerts"
        case .listSilences, .createSilence:
            return "/api/v1/silences"
        case .deleteSilence(let id):
            let encoded = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
            return "/api/v1/silences/\(encoded)"
        case .registerDevice:
            return "/api/v1/devices"
        case .unregisterDeviceByToken:
            return "/api/v1/devices/by-token"
        case .triggerTestAlert:
            return "/api/v1/test-alert"
        }
    }

    var method: String {
        switch self {
        case .getStatus, .getAlerts, .listSilences:
            return "GET"
        case .deleteSilence, .unregisterDeviceByToken:
            return "DELETE"
        case .createSilence, .registerDevice, .triggerTestAlert:
            return "POST"
        }
    }

    var queryItems: [URLQueryItem]? {
        switch self {
        case .getAlerts(let limit, let offset, let site):
            var items = [
                URLQueryItem(name: "limit", value: "\(limit)"),
                URLQueryItem(name: "offset", value: "\(offset)")
            ]
            if let site, !site.isEmpty {
                items.append(URLQueryItem(name: "site", value: site))
            }
            return items
        case .unregisterDeviceByToken(let token):
            return [URLQueryItem(name: "token", value: token)]
        default:
            return nil
        }
    }

    func jsonBody() throws -> Data? {
        switch self {
        case .createSilence(let matchers, let durationSeconds, let comment):
            struct Payload: Encodable {
                let matchers: [SilenceMatcher]
                let durationSeconds: Int
                let comment: String?
                enum CodingKeys: String, CodingKey {
                    case matchers, comment
                    case durationSeconds = "duration_seconds"
                }
            }
            return try JSONEncoder().encode(
                Payload(matchers: matchers, durationSeconds: durationSeconds, comment: comment)
            )
        case .registerDevice(let token, let platform, let sandbox):
            struct Payload: Encodable {
                let token: String
                let platform: String
                let sandbox: Bool
            }
            return try JSONEncoder().encode(
                Payload(token: token, platform: platform, sandbox: sandbox)
            )
        case .triggerTestAlert(let action, let severity):
            struct Payload: Encodable {
                let action: String
                let severity: String
            }
            return try JSONEncoder().encode(
                Payload(action: action, severity: severity)
            )
        default:
            return nil
        }
    }
}

actor HTTPClient {
    static let shared = HTTPClient()
    private let keychain = KeychainService.shared

    private init() {}

    func request<T: Decodable>(
        _ endpoint: Endpoint,
        overrideServerURL: String? = nil,
        overrideToken: String? = nil
    ) async throws -> T {
        let data = try await executeRequest(
            endpoint,
            overrideServerURL: overrideServerURL,
            overrideToken: overrideToken
        )

        if data.isEmpty, let empty = EmptyResponse() as? T {
            return empty
        }

        do {
            let wrapped = try Self.jsonDecoder.decode(APIResponse<T>.self, from: data)
            return wrapped.data
        } catch {
            throw APIError.decodingError(error)
        }
    }

    nonisolated(unsafe) private static let isoWithFractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    nonisolated(unsafe) private static let isoWithoutFractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()

    private static let jsonDecoder: JSONDecoder = {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .custom { d in
            let container = try d.singleValueContainer()
            let s = try container.decode(String.self)
            if let date = isoWithFractional.date(from: s) ?? isoWithoutFractional.date(from: s) {
                return date
            }
            throw DecodingError.dataCorruptedError(in: container, debugDescription: "Invalid ISO8601 date: \(s)")
        }
        return decoder
    }()

    private func executeRequest(
        _ endpoint: Endpoint,
        overrideServerURL: String?,
        overrideToken: String?
    ) async throws -> Data {
        let base = KeychainService.normalizeServerURL(overrideServerURL ?? keychain.loadServerURL())
        guard !base.isEmpty, var components = URLComponents(string: base + endpoint.path) else {
            throw APIError.invalidURL
        }
        if let items = endpoint.queryItems {
            components.queryItems = items
        }
        guard let url = components.url else {
            throw APIError.invalidURL
        }

        var urlRequest = URLRequest(url: url)
        urlRequest.httpMethod = endpoint.method
        urlRequest.timeoutInterval = 15
        urlRequest.setValue("application/json", forHTTPHeaderField: "Accept")

        if let token = (overrideToken ?? keychain.loadAPIToken())?.trimmingCharacters(in: .whitespacesAndNewlines),
           !token.isEmpty {
            urlRequest.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }

        if let body = try endpoint.jsonBody() {
            urlRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
            urlRequest.httpBody = body
        }

        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await URLSession.shared.data(for: urlRequest)
        } catch {
            throw APIError.networkError(error)
        }

        guard let httpResponse = response as? HTTPURLResponse else {
            throw APIError.networkError(URLError(.badServerResponse))
        }

        if httpResponse.statusCode == 401 {
            throw APIError.unauthorized
        }

        if !(200..<300).contains(httpResponse.statusCode) {
            if let errorResponse = try? JSONDecoder().decode(APIErrorResponse.self, from: data),
               let message = errorResponse.error ?? errorResponse.message {
                throw APIError.serverError(message)
            }
            throw APIError.serverError("HTTP \(httpResponse.statusCode)")
        }

        if httpResponse.statusCode == 204 {
            return Data()
        }

        return data
    }
}
