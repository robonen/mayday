import SwiftUI

enum NotificationSeverity: String {
    case critical
    case warning
    case info
    case success

    var icon: String {
        switch self {
        case .critical: return "exclamationmark.triangle.fill"
        case .warning:  return "exclamationmark.circle.fill"
        case .info:     return "info.circle.fill"
        case .success:  return "checkmark.seal.fill"
        }
    }

    var color: Color {
        switch self {
        case .critical: return .brand
        case .warning:  return .warning
        case .info:     return .info
        case .success:  return .success
        }
    }

    init(rawSeverity: String) {
        self = NotificationSeverity(rawValue: rawSeverity.lowercased()) ?? .info
    }

    init(from metadata: [String: String]?) {
        let raw = metadata?["severity"]?.lowercased() ?? ""
        self = NotificationSeverity(rawValue: raw) ?? .info
    }
}

enum DurationFormatter {
    static func short(_ seconds: TimeInterval) -> String {
        let total = max(0, Int(seconds))
        if total < 60 {
            return "\(total) с"
        }
        let mins = total / 60
        if mins < 60 {
            return "\(mins) мин"
        }
        let hours = mins / 60
        let remMins = mins % 60
        if hours < 24 {
            return remMins > 0 ? "\(hours) ч \(remMins) мин" : "\(hours) ч"
        }
        let days = hours / 24
        let remHours = hours % 24
        return remHours > 0 ? "\(days) д \(remHours) ч" : "\(days) д"
    }
}

struct NotificationIconView: View {
    let severity: NotificationSeverity
    let isActive: Bool

    var body: some View {
        ZStack {
            Circle()
                .fill(isActive ? .white.opacity(0.24) : severity.color.opacity(0.12))
                .frame(width: 40, height: 40)
            Image(systemName: severity.icon)
                .font(.body)
                .foregroundStyle(isActive ? .white : severity.color)
        }
    }
}

#Preview {
    HStack(spacing: 16) {
        NotificationIconView(severity: .critical, isActive: true)
        NotificationIconView(severity: .warning, isActive: false)
        NotificationIconView(severity: .info, isActive: false)
        NotificationIconView(severity: .success, isActive: false)
    }
    .padding()
}
