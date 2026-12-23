import SwiftUI

@main
struct HasteApp: App {
    @StateObject private var remote = Remote()

    var body: some Scene {
        WindowGroup {
            Home()
                .environmentObject(remote)
        }
    }
}
