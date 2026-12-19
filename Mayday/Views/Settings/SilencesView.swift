import SwiftUI

struct SilencesView: View {
    var showsDismissButton = true

    @State private var viewModel = SettingsViewModel()
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Group {
            switch viewModel.silencesState {
            case .loading where viewModel.silences.isEmpty:
                ProgressView()
            case .failed(let error) where viewModel.silences.isEmpty:
                ContentUnavailableView(
                    "loading_error",
                    systemImage: "exclamationmark.triangle",
                    description: Text(error)
                )
            default:
                if viewModel.silences.isEmpty {
                    ContentUnavailableView(
                        "no_silences_title",
                        systemImage: "bell.fill",
                        description: Text("no_silences_description")
                    )
                } else {
                    List {
                        ForEach(viewModel.silences) { silence in
                            SilenceRow(silence: silence) {
                                Task { await viewModel.expireSilence(silence) }
                            }
                        }
                    }
                    .listStyle(.insetGrouped)
                }
            }
        }
        .navigationTitle("silences_title")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if showsDismissButton {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("done_button") { dismiss() }
                }
            }
        }
        .task {
            await viewModel.loadSilences()
        }
        .refreshable {
            await viewModel.loadSilences()
        }
    }
}

private struct SilenceRow: View {
    let silence: AlertSilence
    let onExpire: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(silence.matchers.map(\.formatted).joined(separator: ", "))
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)

                Spacer()

                Button(role: .destructive) {
                    onExpire()
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Text("unsilence_button"))
            }

            if !silence.comment.isEmpty {
                Text(silence.comment)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            HStack {
                Label(
                    silence.endsAt.formatted(date: .abbreviated, time: .shortened),
                    systemImage: "clock"
                )
                .font(.caption)
                .foregroundStyle(.secondary)

                Spacer()

                if !silence.createdBy.isEmpty {
                    Text(silence.createdBy)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
            }
        }
        .padding(.vertical, 4)
        .swipeActions(edge: .trailing) {
            Button("unsilence_button", role: .destructive) {
                onExpire()
            }
        }
    }
}

#Preview {
    NavigationStack {
        SilencesView()
    }
}
