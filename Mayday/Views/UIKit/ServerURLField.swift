import SwiftUI
import UIKit

enum ServerScheme: String, CaseIterable {
    case https
    case http

    var prefix: String { "\(rawValue)://" }

    var icon: String {
        switch self {
        case .https: "lock.fill"
        case .http: "network"
        }
    }

    var tint: Color {
        switch self {
        case .https: .success
        case .http: .warning
        }
    }

    mutating func toggle() {
        self = (self == .https) ? .http : .https
    }
}

/// Ergonomic URL input tailored for iOS keyboards: separates the `https://` /
/// `http://` scheme into a one-tap toggle pill, auto-parses pasted full URLs,
/// and provides a quick production preset + clear button.
struct ServerURLField: View {
    @Binding var url: String
    var onSubmit: (() -> Void)?

    @State private var scheme: ServerScheme = .https
    @State private var hostAndPath = ""

    private var isProductionPreset: Bool {
        KeychainService.normalizeServerURL(url) == BuildEnvironment.productionServerURL
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Button {
                    scheme.toggle()
                    syncCombinedURL()
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: scheme.icon)
                            .font(.caption2.weight(.bold))
                        Text(scheme.prefix)
                            .font(.footnote.monospaced().weight(.semibold))
                    }
                    .foregroundStyle(scheme.tint)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 6)
                    .background(
                        scheme.tint.opacity(0.14),
                        in: .rect(cornerRadius: 9, style: .continuous)
                    )
                }
                .buttonStyle(.plain)
                .sensoryFeedback(.selection, trigger: scheme)
                .accessibilityLabel(Text("url_scheme_toggle_accessibility"))

                TextField("net.robonen.ru/mayday", text: $hostAndPath)
                    .keyboardType(.URL)
                    .textContentType(.URL)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .submitLabel(.next)
                    .onSubmit { onSubmit?() }
                    .onChange(of: hostAndPath) { _, newValue in
                        ingestInput(newValue)
                    }

                if !hostAndPath.isEmpty {
                    Button {
                        hostAndPath = ""
                        syncCombinedURL()
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.tertiary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Text("clear_field_accessibility"))
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 10)
            .background(Color(.secondarySystemBackground))
            .compositingGroup()
            .clipShape(.rect(cornerRadius: 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .stroke(Color.primary.opacity(0.08), lineWidth: 1)
            )

            HStack(spacing: 8) {
                if !isProductionPreset {
                    Button {
                        applyFullURL(BuildEnvironment.productionServerURL)
                    } label: {
                        Label("net.robonen.ru/mayday", systemImage: "sparkles")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(
                                Color(.secondarySystemBackground),
                                in: Capsule()
                            )
                    }
                    .buttonStyle(.plain)
                }

                Button {
                    if let pasted = UIPasteboard.general.string, !pasted.isEmpty {
                        applyFullURL(pasted)
                    }
                } label: {
                    Label("paste_url_chip", systemImage: "doc.on.clipboard")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(
                            Color(.secondarySystemBackground),
                            in: Capsule()
                        )
                }
                .buttonStyle(.plain)

                Spacer(minLength: 0)
            }
        }
        .onAppear {
            applyFullURL(url)
        }
        .onChange(of: url) { _, externalURL in
            let currentNormalized = KeychainService.normalizeServerURL(
                hostAndPath.isEmpty ? "" : scheme.prefix + hostAndPath
            )
            if KeychainService.normalizeServerURL(externalURL) != currentNormalized {
                applyFullURL(externalURL)
            }
        }
    }

    private func applyFullURL(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let (parsedScheme, remainder) = Self.splitScheme(trimmed)
        if let parsedScheme {
            scheme = parsedScheme
        }
        hostAndPath = remainder
        syncCombinedURL()
    }

    private func ingestInput(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let (parsedScheme, remainder) = Self.splitScheme(trimmed)
        if let parsedScheme {
            scheme = parsedScheme
            if hostAndPath != remainder {
                hostAndPath = remainder
                return
            }
        }
        syncCombinedURL()
    }

    private func syncCombinedURL() {
        var clean = hostAndPath.trimmingCharacters(in: .whitespacesAndNewlines)
        while clean.hasSuffix("/") {
            clean.removeLast()
        }
        url = clean.isEmpty ? "" : scheme.prefix + clean
    }

    private static func splitScheme(_ raw: String) -> (ServerScheme?, String) {
        let lower = raw.lowercased()
        if lower.hasPrefix("https://") {
            let stripped = String(raw.dropFirst("https://".count))
            return (.https, stripped)
        }
        if lower.hasPrefix("http://") {
            let stripped = String(raw.dropFirst("http://".count))
            return (.http, stripped)
        }
        return (nil, raw)
    }
}

#Preview {
    ServerURLField(url: .constant("https://net.robonen.ru/mayday"))
        .padding()
}
