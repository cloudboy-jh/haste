import SwiftUI

@main
struct HasteApp: App {
    @StateObject private var remote = Remote()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Home()
                .environmentObject(remote)
                .onChange(of: phase, initial: true) { _, phase in
                    remote.setActive(phase == .active)
                    if phase == .background { remote.enteredBackground() }
                }
        }
    }
}
