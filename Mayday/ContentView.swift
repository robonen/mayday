import SwiftUI

struct ContentView: View {
    @Environment(AuthViewModel.self) private var authViewModel

    var body: some View {
        Group {
            switch authViewModel.session {
            case .checking:
                Color(.systemBackground)
                    .ignoresSafeArea()
            case .connected:
                NotificationsView()
            case .disconnected:
                LoginView()
            }
        }
        .task {
            await authViewModel.checkAuthStatus()
        }
    }
}

#Preview {
    ContentView()
        .environment(AuthViewModel())
}
