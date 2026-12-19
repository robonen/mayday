import SwiftUI

struct NotificationDetailView: View {
    let incidentId: String
    var viewModel: NotificationsViewModel

    @Environment(\.openURL) private var openURL
    @State private var scopeToInstance = true
    @State private var silenceAppliedTrigger = false

    private var incident: AlertIncident? {
        viewModel.incident(withId: incidentId)
    }

    var body: some View {
        Group {
            if let incident {
                scrollContent(incident)
            } else {
                ContentUnavailableView(
                    "incident_not_found",
                    systemImage: "magnifyingglass"
                )
            }
        }
        .background(Color(.systemGroupedBackground))
        .navigationTitle("details_section")
        .navigationBarTitleDisplayMode(.inline)
        .sensoryFeedback(.success, trigger: silenceAppliedTrigger)
    }

    private func scrollContent(_ incident: AlertIncident) -> some View {
        ScrollView {
            VStack(spacing: 0) {
                headerSection(incident)

                VStack(spacing: 16) {
                    if incident.state != .resolved {
                        triageCard(incident)
                    }

                    detailsCard(incident)

                    if !incident.displayLabels.isEmpty {
                        metadataCard(incident.displayLabels)
                    }

                    statusCard(incident)

                    grafanaButton(for: incident)
                }
                .padding(.horizontal, 16)
                .padding(.top, 20)
                .padding(.bottom, 32)
            }
        }
    }

    // MARK: - Hero Header

    private func headerSection(_ incident: AlertIncident) -> some View {
        let severity = NotificationSeverity(rawSeverity: incident.severity)
        return VStack(spacing: 16) {
            ZStack {
                Circle()
                    .fill(Color(.secondarySystemGroupedBackground))
                    .frame(width: 88, height: 88)
                    .shadow(color: severity.color.opacity(0.3), radius: 12, y: 4)
                Circle()
                    .fill(severity.color.opacity(0.15))
                    .frame(width: 80, height: 80)
                Image(systemName: severity.icon)
                    .font(.system(size: 32))
                    .foregroundStyle(severity.color)
            }

            VStack(spacing: 6) {
                Text(incident.alertname)
                    .font(.title3.bold())
                    .multilineTextAlignment(.center)

                Text(incident.subtitle)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }

            statusBadge(for: incident)
        }
        .padding(.vertical, 24)
        .frame(maxWidth: .infinity)
    }

    private func statusBadge(for incident: AlertIncident) -> some View {
        let (text, color): (String, Color) = switch incident.state {
        case .firing:
            (
                String(localized: "status_firing"),
                NotificationSeverity(rawSeverity: incident.severity) == .warning ? .warning : .brand
            )
        case .suppressed:
            (
                incident.isSilenced
                    ? String(localized: "status_silenced")
                    : String(localized: "status_inhibited"),
                .warning
            )
        case .resolved:
            (String(localized: "status_resolved"), .success)
        }

        return Text(text)
            .font(.caption.bold())
            .foregroundStyle(color)
            .padding(.horizontal, 14)
            .padding(.vertical, 6)
            .background(color.opacity(0.12))
            .clipShape(Capsule())
    }

    // MARK: - Silence / Triage Card

    private func triageCard(_ incident: AlertIncident) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(
                incident.isSilenced ? "silence_active_section" : "silence_quick_section",
                systemImage: "bell.slash.fill"
            )
            .font(.subheadline.bold())
            .foregroundStyle(.primary)

            if incident.isSilenced {
                Text("silence_active_description")
                    .font(.footnote)
                    .foregroundStyle(.secondary)

                Button {
                    Task {
                        if await viewModel.unsilence(incident) {
                            silenceAppliedTrigger.toggle()
                        }
                    }
                } label: {
                    HStack {
                        if viewModel.triage.isWorking {
                            ProgressView()
                                .padding(.trailing, 4)
                        }
                        Text("unsilence_button")
                            .font(.subheadline.bold())
                    }
                    .foregroundStyle(.brand)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 12)
                    .background(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .fill(Color.brand.opacity(0.1))
                    )
                }
                .disabled(viewModel.triage.isWorking)
            } else {
                if incident.labels["instance"] != nil {
                    Toggle("silence_only_this_instance", isOn: $scopeToInstance)
                        .font(.footnote)
                        .tint(.brand)
                }

                HStack(spacing: 10) {
                    silenceDurationButton(incident, title: "1 ч", seconds: 3600)
                    silenceDurationButton(incident, title: "4 ч", seconds: 4 * 3600)
                    silenceDurationButton(incident, title: "24 ч", seconds: 24 * 3600)
                }
            }

            if let actionError = viewModel.triage.errorMessage {
                Text(actionError)
                    .font(.caption)
                    .foregroundStyle(.brand)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 16, style: .continuous))
        .shadow(color: .black.opacity(0.04), radius: 6, y: 2)
    }

    private func silenceDurationButton(_ incident: AlertIncident, title: String, seconds: Int) -> some View {
        Button {
            Task {
                if await viewModel.silence(
                    incident,
                    durationSeconds: seconds,
                    scopeToInstance: scopeToInstance
                ) {
                    silenceAppliedTrigger.toggle()
                }
            }
        } label: {
            Text(title)
                .font(.subheadline.bold())
                .foregroundStyle(.primary)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 11)
                .background(Color(.systemGroupedBackground))
                .clipShape(.rect(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(viewModel.triage.isWorking)
    }

    // MARK: - Details Card

    private func detailsCard(_ incident: AlertIncident) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("details_section", systemImage: "doc.text.fill")
                .font(.subheadline.bold())
                .foregroundStyle(.primary)

            Text(incident.summary)
                .font(.body.weight(.medium))
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)

            if let description = incident.description, !description.isEmpty {
                Text(description)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 16, style: .continuous))
        .shadow(color: .black.opacity(0.04), radius: 6, y: 2)
    }

    // MARK: - Labels Grid Card

    private func metadataCard(_ labels: [String: String]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("labels_section", systemImage: "tag.fill")
                .font(.subheadline.bold())
                .foregroundStyle(.primary)

            let sortedKeys = labels.keys.sorted()
            if sortedKeys.count == 1, let key = sortedKeys.first {
                metadataItem(key: key, value: labels[key] ?? "")
            } else {
                LazyVGrid(
                    columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)],
                    spacing: 12
                ) {
                    ForEach(sortedKeys, id: \.self) { key in
                        metadataItem(key: key, value: labels[key] ?? "")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 16, style: .continuous))
        .shadow(color: .black.opacity(0.04), radius: 6, y: 2)
    }

    private func metadataItem(key: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(key)
                .font(.caption)
                .foregroundStyle(.secondary)
                .textCase(.uppercase)
            Text(value)
                .font(.subheadline.bold())
                .foregroundStyle(.primary)
                .lineLimit(2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
        .background(Color(.systemGroupedBackground))
        .clipShape(.rect(cornerRadius: 12, style: .continuous))
    }

    // MARK: - Timeline Card

    private func statusCard(_ incident: AlertIncident) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("status_section", systemImage: "clock.fill")
                .font(.subheadline.bold())
                .foregroundStyle(.primary)

            VStack(spacing: 8) {
                infoRow(
                    icon: "flame.fill",
                    label: String(localized: "started_at_label"),
                    value: incident.startsAt.formatted(date: .abbreviated, time: .shortened)
                )
                Divider()
                infoRow(
                    icon: "hourglass",
                    label: String(localized: "duration_label"),
                    value: DurationFormatter.short(incident.durationInterval)
                )
                if let endsAt = incident.endsAt {
                    Divider()
                    infoRow(
                        icon: "checkmark.circle.fill",
                        label: String(localized: "resolved_at_label"),
                        value: endsAt.formatted(date: .abbreviated, time: .shortened)
                    )
                }
                Divider()
                infoRow(
                    icon: "number",
                    label: "Fingerprint",
                    value: String(incident.fingerprint.prefix(16))
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 16, style: .continuous))
        .shadow(color: .black.opacity(0.04), radius: 6, y: 2)
    }

    private func infoRow(icon: String, label: String, value: String) -> some View {
        HStack {
            Image(systemName: icon)
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(width: 20)
            Text(label)
                .font(.subheadline)
                .foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .font(.subheadline.monospacedDigit())
                .foregroundStyle(.primary)
        }
    }

    // MARK: - Open Grafana

    @ViewBuilder
    private func grafanaButton(for incident: AlertIncident) -> some View {
        if let url = URL(string: viewModel.grafanaURL) {
            Button {
                openURL(url)
            } label: {
                Label("open_grafana_button", systemImage: "chart.xyaxis.line")
                    .font(.headline)
                    .foregroundStyle(.brand)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 14)
                    .background(
                        RoundedRectangle(cornerRadius: 16, style: .continuous)
                            .fill(Color.brand.opacity(0.1))
                    )
            }
        }
    }
}
