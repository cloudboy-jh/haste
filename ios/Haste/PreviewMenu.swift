#if DEBUG
import SwiftUI

enum PreviewScene: String, CaseIterable {
    case idle = "Idle"
    case activity = "Activity"
    case followUp = "Voice follow-up"
    case changed = "Session changed"
    case viewOnly = "View only"
    case workFinished = "Work finished"
    case listening = "Listening"
    case noField = "No Mac field"
    case command = "Command"
    case finishing = "Finishing"
    case running = "Running"
    case approval = "Approval"
    case done = "Success"
    case error = "Failure"
    case tasks = "Task card"
    case answer = "Answer"
}

extension WorkFeed {
    static var sample: WorkFeed {
        let now = UInt64(Date.now.timeIntervalSince1970 * 1000)
        let workers: [WorkItem.Worker] = [
            .init(name: "Layout", model: "GPT-6.3 Astra", state: "finished"),
            .init(name: "Restoration", model: "GPT-6.3 Astra", state: "waiting"),
            .init(name: "Tests", model: nil, state: "finished")
        ]
        return WorkFeed(machine: "sample-mac", items: [
            WorkItem(id: "restore", revision: "restore-2", title: "Restore split panes", source: "Compi", harness: "OMP",
                     model: "GPT-6.3 Astra", project: "Compi", state: "waiting",
                     detail: "Restore each pane’s previous working folder too?", updated_ms: now - 90_000,
                     workers: workers, action: "answer", choices: ["Layout only", "Layout and folder"]),
            WorkItem(id: "voice", revision: "voice-1", title: "Voice shortcuts", source: "Compi", harness: "OMP",
                     model: "GPT-6.3 Astra", project: "Haste", state: "working", detail: "Running tests",
                     updated_ms: now - 360_000, workers: [], action: nil, choices: []),
            WorkItem(id: "reconnect", revision: "connection-1", title: "Fix reconnects", source: "OMP", harness: "OMP",
                     model: nil, project: "Compi", state: "working", detail: "Editing",
                     updated_ms: now - 720_000, workers: [], action: nil, choices: []),
            WorkItem(id: "layout", revision: "layout-3", title: "Check the pane layout", source: "Compi", harness: "OMP",
                     model: "GPT-6.3 Astra", project: "Compi", state: "finished", detail: "Turn finished",
                     updated_ms: now - 900_000, workers: [], action: "follow_up", choices: []),
            WorkItem(id: "task", revision: "task-4", title: "Haste task", source: "Haste", harness: "Haste",
                     model: nil, project: nil, state: "cancelled", detail: "Stopped on Mac",
                     updated_ms: now - 1_800_000, workers: [], action: nil, choices: []),
            WorkItem(id: "idle", revision: "idle-1", title: "Search index", source: "Compi", harness: "OMP",
                     model: nil, project: "Mimir", state: "idle", detail: "Idle",
                     updated_ms: now - 2_400_000, workers: [], action: "follow_up", choices: [])
        ], sources: ["Compi", "OMP", "Haste"], unavailable: [])
    }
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
