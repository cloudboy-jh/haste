#if DEBUG
import SwiftUI

enum PreviewScene: String, CaseIterable {
    case idle = "Idle"
    case listening = "Listening"
    case finishing = "Finishing"
    case running = "Running"
    case approval = "Approval"
    case done = "Success"
    case error = "Failure"
    case tasks = "Task card"
    case answer = "Answer"
}

struct PreviewMenu: View {
    let select: (PreviewScene) -> Void

    var body: some View {
        Menu {
            ForEach(PreviewScene.allCases, id: \.self) { scene in
                Button(scene.rawValue) { select(scene) }
            }
        } label: {
            Label("Preview", systemImage: "play.rectangle.on.rectangle")
                .labelStyle(.iconOnly)
                .frame(width: 44, height: 44)
                .background(Color.mercury.opacity(0.12), in: .rect(cornerRadius: 15))
        }
        .accessibilityIdentifier("previewMenu")
    }
}
#endif
