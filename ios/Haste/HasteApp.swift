import SwiftUI

@main
struct HasteApp: App {
    #if HASTE_PUSH
    @UIApplicationDelegateAdaptor(ActivityPush.self) private var push
    private var fleet: MachineFleet { push.fleet }
    #else
    @StateObject private var fleet = MachineFleet()
    #endif

    var body: some Scene {
        WindowGroup {
            FleetHome(fleet: fleet)
                .onOpenURL { url in
                    if let key = ReviewLink.command.key(in: url) {
                        fleet.openCommandReview(key)
                    }
                    #if HASTE_PUSH
                    if let key = ReviewLink.work.key(in: url) { push.open(key) }
                    #endif
                }
        }
    }
}

private struct FleetHome: View {
    @ObservedObject var fleet: MachineFleet

    var body: some View {
        Home()
            .environmentObject(fleet.selected)
            .environmentObject(fleet)
    }
}
