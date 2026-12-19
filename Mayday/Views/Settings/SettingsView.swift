import SwiftUI

struct SettingsView: View {
    @Environment(AuthViewModel.self) private var authViewModel
    @State private var viewModel = SettingsViewModel()
    @Environment(\.dismiss) private var dismiss
    @State private var confirmingDisconnect = false

    var body: some View {
        NavigationStack {
            Form {
                Section("gateway_section") {
                    LabeledContent("server_label", value: authViewModel.serverURL)

                    if let status = viewModel.status ?? authViewModel.serverStatus {
                        LabeledContent("Alertmanager") {
                            StatusDotLabel(
                                ok: status.alertmanagerReachable,
                                okText: String(localized: "status_online"),
                                failText: status.alertmanagerConfigured
                                    ? String(localized: "status_offline")
                                    : String(localized: "status_not_configured")
                            )
                        }

                        LabeledContent("APNs / Live Activity") {
                            StatusDotLabel(
                                ok: status.apnsConfigured,
                                okText: String(localized: "status_enabled"),
                                failText: String(localized: "status_not_configured")
                            )
                        }

                        LabeledContent("home_watcher_label") {
                            StatusDotLabel(
                                ok: status.watcher.state == .ok,
                                okText: String(localized: "watcher_status_ok"),
                                failText: status.watcher.state.rawValue
                            )
                        }
                    }
                }

                Section("alertmanager_section") {
                    NavigationLink {
                        SilencesView(showsDismissButton: false)
                    } label: {
                        HStack {
                            Image(systemName: "bell.slash")
                                .foregroundStyle(.secondary)
                                .frame(width: 22)
                            Text("silences_title")
                            Spacer()
                            if !viewModel.silences.isEmpty {
                                Text("\(viewModel.silences.count)")
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }

                    Button {
                        if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                            UIApplication.shared.open(url)
                        }
                    } label: {
                        HStack {
                            Image(systemName: "bell.badge")
                                .foregroundStyle(.secondary)
                                .frame(width: 22)
                            Text("push_notifications")
                                .foregroundStyle(.primary)
                        }
                    }

                    NavigationLink {
                        DiagnosticsView(viewModel: viewModel)
                    } label: {
                        HStack {
                            Image(systemName: "ladybug")
                                .foregroundStyle(.secondary)
                                .frame(width: 22)
                            Text("diagnostics_menu_title")
                        }
                    }
                }

                Section {
                    Button("disconnect_button", role: .destructive) {
                        confirmingDisconnect = true
                    }
                    .confirmationDialog(
                        "disconnect_confirm",
                        isPresented: $confirmingDisconnect,
                        titleVisibility: .visible
                    ) {
                        Button("disconnect_action", role: .destructive) {
                            Task {
                                await authViewModel.disconnect()
                                dismiss()
                            }
                        }
                        Button("cancel", role: .cancel) {}
                    }
                }
            }
            .navigationTitle("settings_title")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("done_button") { dismiss() }
                }
            }
            .task {
                await viewModel.loadAll()
            }
        }
    }
}

struct StatusDotLabel: View {
    let ok: Bool
    let okText: String
    let failText: String

    var body: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(ok ? Color.success : Color.warning)
                .frame(width: 7, height: 7)
            Text(ok ? okText : failText)
                .foregroundStyle(ok ? .secondary : .primary)
        }
    }
}

#Preview {
    SettingsView()
        .environment(AuthViewModel())
}
