import SwiftUI

@main
struct HasteApp: App {
    #if HASTE_PUSH
    @UIApplicationDelegateAdaptor(ActivityPush.self) private var push
    private var remote: Remote { push.remote }
    #else
    @StateObject private var remote = Remote()
    #endif

    var body: some Scene {
        WindowGroup {
            Home()
                .environmentObject(remote)
                #if HASTE_PUSH
                .environmentObject(push.live)
                .onOpenURL { push.open($0) }
                #endif
        }
    }
}
