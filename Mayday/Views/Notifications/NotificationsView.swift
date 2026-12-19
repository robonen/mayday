import SwiftUI

struct NotificationsView: View {
    private enum PresentedSheet: String, Identifiable {
        case silences
        case settings
        var id: String { rawValue }
    }

    @Environment(AuthViewModel.self) private var authViewModel
    @State private var viewModel = NotificationsViewModel()
    @State private var presentedSheet: PresentedSheet?

    var body: some View {
        NavigationStack {
            Group {
                switch viewModel.phase {
                case .loading:
                    ProgressView()
                case .failed(let error):
                    ContentUnavailableView(
                        "loading_error",
                        systemImage: "exclamationmark.triangle",
                        description: Text(error)
                    )
                case .loaded:
                    alertsScrollContent
                }
            }
            .background(Color(.systemGroupedBackground))
            .navigationTitle("Mayday")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        presentedSheet = .silences
                    } label: {
                        Image(systemName: viewModel.suppressedAlerts.isEmpty ? "bell.slash" : "bell.slash.fill")
                            .foregroundStyle(viewModel.suppressedAlerts.isEmpty ? Color.secondary : Color.warning)
                    }
                    .accessibilityLabel(Text("silences_title"))
                }

                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        presentedSheet = .settings
                    } label: {
                        Image(systemName: "gearshape.fill")
                            .foregroundStyle(.secondary)
                    }
                    .accessibilityLabel(Text("settings_title"))
                }
            }
            .sheet(item: $presentedSheet) { sheet in
                switch sheet {
                case .settings:
                    SettingsView()
                        .environment(authViewModel)
                case .silences:
                    NavigationStack {
                        SilencesView(showsDismissButton: true)
                    }
                }
            }
            .navigationDestination(for: String.self) { incidentId in
                NotificationDetailView(incidentId: incidentId, viewModel: viewModel)
            }
            .task {
                await viewModel.load()
                viewModel.startPolling()
            }
            .onDisappear {
                viewModel.stopPolling()
            }
            .refreshable {
                await viewModel.load()
            }
        }
    }

    private var alertsScrollContent: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                if let watcher = viewModel.watcher, watcher.state != .ok {
                    WatcherWarningBanner(watcher: watcher)
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                        .padding(.bottom, 4)
                } else if !viewModel.alertmanagerReachable {
                    OfflineCacheBanner()
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                        .padding(.bottom, 4)
                }

                if viewModel.sites.count > 1 || viewModel.selectedSite != nil {
                    SiteFilterBar(
                        sites: viewModel.sites,
                        selectedSite: viewModel.selectedSite
                    ) { site in
                        Task { await viewModel.selectSite(site) }
                    }
                }

                if viewModel.isEmpty {
                    ContentUnavailableView(
                        "all_systems_nominal",
                        systemImage: "checkmark.shield.fill",
                        description: Text("no_notifications_description")
                    )
                    .symbolRenderingMode(.hierarchical)
                    .foregroundStyle(.success, .primary)
                    .padding(.top, 64)
                } else {
                    if viewModel.firingAlerts.isEmpty && viewModel.suppressedAlerts.isEmpty {
                        HealthySummaryBanner()
                    }

                    if !viewModel.firingAlerts.isEmpty {
                        FeedSectionHeader(
                            title: String(localized: "alerts_firing_section"),
                            count: viewModel.firingAlerts.count
                        )
                        ForEach(viewModel.firingAlerts) { incident in
                            NavigationLink(value: incident.id) {
                                ActiveNotificationCard(incident: incident)
                            }
                            .buttonStyle(.plain)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 12)
                        }
                    }

                    if !viewModel.suppressedAlerts.isEmpty {
                        FeedSectionHeader(
                            title: String(localized: "alerts_suppressed_section"),
                            count: viewModel.suppressedAlerts.count
                        )
                        ForEach(viewModel.suppressedAlerts) { incident in
                            NavigationLink(value: incident.id) {
                                SuppressedNotificationCard(incident: incident)
                            }
                            .buttonStyle(.plain)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 12)
                        }
                    }

                    if !viewModel.historyAlerts.isEmpty {
                        FeedSectionHeader(
                            title: String(localized: "alerts_history_section"),
                            count: nil
                        )
                        ForEach(viewModel.historyAlerts) { incident in
                            NavigationLink(value: incident.id) {
                                ResolvedNotificationCard(incident: incident)
                            }
                            .buttonStyle(.plain)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 12)
                            .onAppear {
                                if incident.id == viewModel.historyAlerts.last?.id {
                                    Task { await viewModel.loadMoreHistory() }
                                }
                            }
                        }
                    }

                    if viewModel.pagination == .loadingMore {
                        ProgressView()
                            .padding(.vertical, 20)
                    }
                }
            }
            .padding(.top, 4)
            .padding(.bottom, 20)
        }
    }
}

// MARK: - Extracted Feed Subviews

private struct SiteFilterBar: View {
    let sites: [String]
    let selectedSite: String?
    let onSelect: (String?) -> Void

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                chip(title: String(localized: "filter_all_sites"), site: nil)
                ForEach(sites, id: \.self) { site in
                    chip(title: site, site: site)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
        }
        .sensoryFeedback(.selection, trigger: selectedSite)
    }

    private func chip(title: String, site: String?) -> some View {
        let isSelected = selectedSite == site
        return Button {
            onSelect(site)
        } label: {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(isSelected ? .white : .primary)
                .padding(.horizontal, 14)
                .padding(.vertical, 7)
                .background(
                    Capsule()
                        .fill(isSelected ? Color.brand : Color(.secondarySystemGroupedBackground))
                )
                .overlay(
                    Capsule()
                        .stroke(Color.primary.opacity(isSelected ? 0 : 0.06), lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }
}

private struct HealthySummaryBanner: View {
    var body: some View {
        HStack(spacing: 12) {
            ZStack {
                Circle()
                    .fill(Color.success.opacity(0.14))
                    .frame(width: 38, height: 38)
                Image(systemName: "checkmark.shield.fill")
                    .font(.body)
                    .foregroundStyle(.success)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text("all_systems_nominal")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                Text("no_firing_alerts_subtitle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer()
        }
        .padding(14)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 18, style: .continuous))
        .padding(.horizontal, 16)
        .padding(.top, 10)
    }
}

private struct FeedSectionHeader: View {
    let title: String
    let count: Int?

    var body: some View {
        HStack(spacing: 6) {
            Text(title)
                .font(.subheadline)
                .fontWeight(.semibold)
                .foregroundStyle(.secondary)
                .textCase(.uppercase)

            if let count {
                Text("\(count)")
                    .font(.caption2.bold())
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Color(.tertiarySystemFill), in: Capsule())
            }

            Spacer()
        }
        .padding(.horizontal, 20)
        .padding(.top, 16)
        .padding(.bottom, 8)
    }
}

private struct WatcherWarningBanner: View {
    let watcher: WatcherStatus

    private var title: String {
        switch watcher.state {
        case .unreachable:
            String(localized: "watcher_unreachable_title")
        case .monitoringDown:
            String(localized: "watcher_monitoring_down_title")
        case .silent:
            String(localized: "watcher_silent_title")
        case .ok:
            ""
        }
    }

    private var subtitle: String {
        switch watcher.state {
        case .unreachable:
            String(localized: "watcher_unreachable_body")
        case .monitoringDown:
            String(localized: "watcher_monitoring_down_body")
        case .silent:
            String(localized: "watcher_silent_body")
        case .ok:
            ""
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "antenna.radiowaves.left.and.right.slash")
                .font(.title3.weight(.semibold))
                .foregroundStyle(.white)
                .padding(.top, 2)

            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.subheadline.bold())
                    .foregroundStyle(.white)
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(.white.opacity(0.88))
            }

            Spacer(minLength: 0)
        }
        .padding(14)
        .background(
            LinearGradient(
                colors: [Color.brand, Color.brand.opacity(0.85)],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        )
        .clipShape(.rect(cornerRadius: 18, style: .continuous))
    }
}

private struct OfflineCacheBanner: View {
    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "bolt.horizontal.icloud")
                .font(.subheadline)
                .foregroundStyle(.warning)
            Text("alertmanager_offline_cache_banner")
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 14, style: .continuous))
    }
}

// MARK: - Cards

struct ActiveNotificationCard: View {
    let incident: AlertIncident

    private var severity: NotificationSeverity {
        NotificationSeverity(rawSeverity: incident.severity)
    }

    private var accentColor: Color {
        switch severity {
        case .critical: .brand
        case .warning:  .warning
        case .info, .success: .info
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top) {
                NotificationIconView(severity: severity, isActive: true)

                VStack(alignment: .leading, spacing: 2) {
                    Text(incident.alertname)
                        .font(.headline)
                        .foregroundStyle(.white)
                    Text(incident.subtitle)
                        .font(.subheadline)
                        .foregroundStyle(.white.opacity(0.82))
                        .lineLimit(1)
                }

                Spacer()

                Text(incident.startsAt, style: .relative)
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.white.opacity(0.78))
            }

            if !incident.summary.isEmpty {
                Text(incident.summary)
                    .font(.subheadline)
                    .foregroundStyle(.white.opacity(0.9))
                    .lineLimit(2)
            }

            HStack {
                Spacer()
                Text("open_button")
                    .font(.subheadline.bold())
                    .foregroundStyle(accentColor)
                    .padding(.horizontal, 32)
                    .padding(.vertical, 10)
                    .background(Color(.systemBackground))
                    .clipShape(.rect(cornerRadius: 12, style: .continuous))
                Spacer()
            }
        }
        .padding(16)
        .background(
            LinearGradient(
                colors: [accentColor, accentColor.opacity(0.85)],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        )
        .clipShape(.rect(cornerRadius: 20, style: .continuous))
        .shadow(color: accentColor.opacity(0.3), radius: 8, y: 4)
    }
}

struct SuppressedNotificationCard: View {
    let incident: AlertIncident

    private var severity: NotificationSeverity {
        NotificationSeverity(rawSeverity: incident.severity)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                NotificationIconView(severity: severity, isActive: false)

                VStack(alignment: .leading, spacing: 2) {
                    Text(incident.alertname)
                        .font(.headline)
                        .foregroundStyle(.primary)
                    Text(incident.subtitle)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer()

                Text(incident.startsAt, style: .relative)
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }

            if !incident.summary.isEmpty {
                Text(incident.summary)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }

            HStack(spacing: 5) {
                Image(systemName: incident.isSilenced ? "bell.slash.fill" : "arrow.turn.down.right")
                    .font(.caption2)
                    .foregroundStyle(.warning)
                Text(incident.isSilenced ? "status_silenced" : "status_inhibited")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 20, style: .continuous))
        .shadow(color: .black.opacity(0.05), radius: 8, y: 2)
    }
}

struct ResolvedNotificationCard: View {
    let incident: AlertIncident

    private var severity: NotificationSeverity {
        NotificationSeverity(rawSeverity: incident.severity)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                NotificationIconView(severity: severity, isActive: false)

                VStack(alignment: .leading, spacing: 2) {
                    Text(incident.alertname)
                        .font(.headline)
                        .foregroundStyle(.primary)
                    Text(incident.subtitle)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer()

                VStack(alignment: .trailing, spacing: 2) {
                    Text((incident.endsAt ?? incident.updatedAt).formatted(date: .abbreviated, time: .omitted))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text((incident.endsAt ?? incident.updatedAt).formatted(date: .omitted, time: .shortened))
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
            }

            if !incident.summary.isEmpty {
                Text(incident.summary)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }

            HStack(spacing: 5) {
                Image(systemName: "checkmark.circle.fill")
                    .font(.caption2)
                    .foregroundStyle(.success)
                Text(
                    "incident_resolved_duration \(DurationFormatter.short(incident.durationInterval))"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground))
        .clipShape(.rect(cornerRadius: 20, style: .continuous))
        .shadow(color: .black.opacity(0.06), radius: 8, y: 2)
    }
}
