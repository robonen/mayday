import SwiftUI

struct LoginView: View {
    private enum Field: Hashable {
        case url
        case token
    }

    @Environment(AuthViewModel.self) private var authViewModel
    @State private var serverURL = BuildEnvironment.defaultServerURL
    @State private var apiToken = ""
    @FocusState private var focusedField: Field?

    private var isFormInvalid: Bool {
        serverURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || apiToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || authViewModel.activity.isBusy
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 24) {
                    Spacer(minLength: 24)

                    VStack(spacing: 10) {
                        Image("Logo")
                            .resizable()
                            .scaledToFit()
                            .frame(width: 84, height: 84)
                            .clipShape(.rect(cornerRadius: 18, style: .continuous))
                            .shadow(color: .brand.opacity(0.25), radius: 12, y: 6)

                        Text("Mayday")
                            .font(.largeTitle.bold())

                        Text("connect_subtitle")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    }
                    .padding(.top, 8)

                    VStack(spacing: 14) {
                        ServerURLField(url: $serverURL) {
                            focusedField = .token
                        }
                        .focused($focusedField, equals: .url)

                        AppSecureField(
                            title: "api_token_placeholder",
                            icon: "key.fill",
                            text: $apiToken
                        ) {
                            submitConnect()
                        }
                        .textContentType(.password)
                        .submitLabel(.go)
                        .focused($focusedField, equals: .token)
                    }

                    if let error = authViewModel.activity.errorMessage {
                        Text(error)
                            .foregroundStyle(.brand)
                            .font(.footnote)
                            .multilineTextAlignment(.center)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }

                    Button {
                        submitConnect()
                    } label: {
                        ZStack {
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .fill(
                                    LinearGradient(
                                        colors: [Color.brand, Color.brand.opacity(0.82)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    )
                                )
                                .frame(height: 52)

                            if authViewModel.activity == .connecting {
                                ProgressView()
                                    .tint(.white)
                            } else {
                                Text("connect_button")
                                    .font(.headline)
                                    .foregroundStyle(.white)
                            }
                        }
                    }
                    .disabled(isFormInvalid)
                    .opacity(isFormInvalid ? 0.6 : 1)

                    Spacer(minLength: 8)
                }
                .cardContainer()
            }
            .scrollDismissesKeyboard(.interactively)
            .appBackground()
            .onAppear {
                serverURL = BuildEnvironment.launchOverrideURL ?? authViewModel.serverURL
                if apiToken.isEmpty, let overrideToken = BuildEnvironment.launchOverrideToken {
                    apiToken = overrideToken
                }
            }
        }
    }

    private func submitConnect() {
        guard !isFormInvalid else { return }
        focusedField = nil
        Task {
            await authViewModel.connect(serverURL: serverURL, apiToken: apiToken)
        }
    }
}

#Preview {
    LoginView()
        .environment(AuthViewModel())
}
