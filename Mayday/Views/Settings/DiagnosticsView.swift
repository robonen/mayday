import SwiftUI

struct DiagnosticsView: View {
    var viewModel: SettingsViewModel

    private var hasDeviceToken: Bool {
        PushNotificationService.shared.lastDeviceToken != nil
    }

    private var hasStartToken: Bool {
        LiveActivityRegistrationService.shared.lastRegisteredStartToken != nil
    }

    private var localActivitiesCount: Int {
        LiveActivityRegistrationService.shared.activeLocalCount
    }

    var body: some View {
        Form {
            Section("diagnostics_device_section") {
                LabeledContent("apns_environment_label", value: BuildEnvironment.environmentLabel)

                LabeledContent("apns_push_token_label") {
                    StatusDotLabel(
                        ok: hasDeviceToken,
                        okText: String(localized: "token_ready_label"),
                        failText: String(localized: "token_waiting_label")
                    )
                }

                LabeledContent("live_activity_start_token_label") {
                    StatusDotLabel(
                        ok: hasStartToken,
                        okText: String(localized: "token_ready_label"),
                        failText: String(localized: "token_waiting_label")
                    )
                }

                if let status = viewModel.status {
                    LabeledContent("devices_registered_label", value: "\(status.counts.devices)")
                    LabeledContent("server_version_label", value: status.version)
                }

                LabeledContent("local_live_activities_label", value: "\(localActivitiesCount)")
            }

            Section {
                Button {
                    Task { await viewModel.fireTestAlert() }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: "flame.fill")
                            .foregroundStyle(.brand)
                            .frame(width: 22)
                        Text("test_alert_fire_button")
                            .foregroundStyle(.brand)
                        Spacer()
                        if viewModel.diagnostic.isRunning {
                            ProgressView()
                        }
                    }
                }
                .disabled(viewModel.diagnostic.isRunning)

                Button {
                    Task { await viewModel.resolveTestAlert() }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(.success)
                            .frame(width: 22)
                        Text("test_alert_resolve_button")
                            .foregroundStyle(.success)
                        Spacer()
                    }
                }
                .disabled(viewModel.diagnostic.isRunning)

                if localActivitiesCount > 0 {
                    Button {
                        Task { await viewModel.clearLocalLiveActivities() }
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "trash")
                                .foregroundStyle(.secondary)
                                .frame(width: 22)
                            Text("clear_local_activities_button")
                                .foregroundStyle(.primary)
                        }
                    }
                    .disabled(viewModel.diagnostic.isRunning)
                }
            } header: {
                Text("diagnostics_section")
            } footer: {
                switch viewModel.diagnostic {
                case .idle, .running:
                    Text("test_alert_footer")
                case .succeeded(let message):
                    Text(message)
                        .foregroundStyle(.success)
                case .failed(let error):
                    Text(error)
                        .foregroundStyle(.brand)
                }
            }
        }
        .navigationTitle("diagnostics_menu_title")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            await viewModel.loadStatus()
        }
    }
}

#Preview {
    NavigationStack {
        DiagnosticsView(viewModel: SettingsViewModel())
    }
}
