#if DEBUG
import ActivityKit
import SwiftUI

enum PreviewScene: String, CaseIterable {
    case idle = "Idle"
    case activity = "Activity"
    case coffee = "Coffee varieties"
    case answersOff = "Agent answers off"
    case disconnect = "Disconnect"
    case followUp = "Voice follow-up"
    case changed = "Session changed"
    case viewOnly = "View only"
    case workFinished = "Work finished"
    case workFailed = "Work blocked"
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

enum PreviewStep: String, CaseIterable {
    case plan = "Plan"
    case build = "Build"
    case test = "Test"
    case blocked = "Blocked"
    case review = "Review"
    case finished = "Finished"

    var next: Self? {
        Self.allCases.drop(while: { $0 != self }).dropFirst().first
    }

    func task(at time: UInt64) -> WorkItem {
        let buildState = self == .build ? "working" : "finished"
        let testState = self == .blocked ? "failed" : (self == .test ? "working" : buildState)
        let workers: [WorkItem.Worker] = self == .plan ? [] : [
            .init(name: "Pane layout", model: "GPT-6.3 Astra", state: buildState, harness: "OMP"),
            .init(name: "Folder restore", model: "Opus 4.6", state: buildState, harness: "Claude Code"),
            .init(name: "Regression tests", model: "Kimi K2.5", state: testState, harness: "OpenCode")
        ]
        var item = WorkItem(id: "restore", revision: rawValue, title: "Restore split panes", source: "Compi", harness: "OMP",
                            model: "GPT-6.3 Astra", project: "Compi", state: "working", detail: "Planning the layout",
                            updated_ms: time, workers: workers, action: nil, choices: [])
        switch self {
        case .plan:
            item.evidence = .init(steps: ["Plan"])
        case .build:
            item.detail = "Building pane and folder restore"
            item.evidence = .init(steps: ["Plan", "Build"])
        case .test:
            item.detail = "Running regression tests"
            item.evidence = .init(steps: ["Plan", "Build", "Test"], passed: 18, failed: 0)
        case .blocked:
            item.state = "failed"
            item.detail = "Two regression tests failed"
            item.evidence = .init(steps: ["Plan", "Build", "Test", "Blocked"], passed: 40, failed: 2)
        case .review:
            item.state = "waiting"
            item.detail = "Restore each pane’s previous working folder too?"
            item.action = "answer"
            item.choices = ["Layout only", "Layout and folder"]
            item.evidence = .init(steps: ["Plan", "Build", "Test", "Review"], passed: 42, failed: 0)
        case .finished:
            item.state = "finished"
            item.detail = "Split panes restored"
            item.action = "follow_up"
            item.evidence = .init(steps: ["Plan", "Build", "Test", "Done"], passed: 42, failed: 0,
                                  changes: .init(files: 3, added: 84, removed: 19))
        }
        return item
    }
}

// The walkthrough has its own ephemeral answers, not fields on sample tasks.
enum PreviewAnswer {
    static func coffee(_ revision: String) -> WorkItem {
        WorkItem(id: "coffee", revision: revision, title: "Coffee guide", source: "OMP", harness: "OMP",
                 model: "GPT-6.3 Astra", project: "Field notes", state: "finished", detail: "Turn finished",
                 updated_ms: UInt64(Date.now.timeIntervalSince1970 * 1000), workers: [], action: "follow_up", choices: [])
    }

    static func text(for ref: WorkRef) -> String? {
        guard ref.machine == "sample-mac" else { return nil }
        switch (ref.id, ref.revision) {
        case ("coffee", "coffee-1"):
            return """
            Coffee beans are the seeds of a fruit called a coffee cherry. Most of the coffee you’ll find in a café comes from two species: Arabica and Robusta.

            Arabica tends to taste sweeter and more aromatic. Robusta usually has more caffeine, a heavier body and a bitter finish.
            """
        case ("coffee", "coffee-2"):
            return """
            Bourbon, Typica and Gesha are all varieties of Arabica. Here’s how I’d choose between them for a pour-over.

            Bourbon often tastes sweet and rounded, with notes of caramel and ripe fruit. It’s a good first bag if you like a gentle cup.

            Typica tends to have a clean, balanced flavor. Look for a washed coffee if you’d like to pick out the acidity without a lot of fruit on top.

            Gesha can taste like jasmine, bergamot and stone fruit. Try it black and let the cup cool a little before you judge it.

            The farm, processing method and roast can change the flavor as much as the variety. For a fair comparison, try two light roasts from the same producer and brew them side by side.
            """
        case ("coffee", "coffee-3"):
            return "I’d start with Bourbon. Try 15 g of coffee to 250 g of water, a medium grind and a three-minute pour-over. If it tastes sharp, grind a little finer next time."
        case ("layout", "layout-3"):
            return "Sign-in now restores your last workspace. If you no longer have access, the workspace picker opens instead. I haven’t tested account switching on a second Mac."
        case ("restore", PreviewStep.finished.rawValue):
            return "Reopening Compi now restores the size and working folder of each split pane. If a folder is missing, that pane opens in the project folder. I tested two- and three-pane layouts."
        default: return nil
        }
    }
}

extension WorkFeed {
    static var sample: WorkFeed {
        let now = UInt64(Date.now.timeIntervalSince1970 * 1000)
        let restore = PreviewStep.review.task(at: now - 120_000)
        func pane(_ tab: Int, _ number: Int) -> WorkItem {
            WorkItem(id: "compi:Sample_Mac-12345:\(tab)-\(number)", revision: "pane-1",
                     title: "Terminal · Session 1 · Tab \(tab) · Pane \(number)", source: "Compi", harness: "Terminal",
                     model: nil, project: "Haste", state: "idle", detail: "Attached terminal in Compi.",
                     updated_ms: 0, workers: [], action: nil, choices: [])
        }
        return WorkFeed(machine: "sample-mac", items: [
            restore,
            WorkItem(id: "tabs", revision: "tabs-1", title: "Close duplicate tabs", source: "Haste", harness: "Haste",
                     model: nil, project: "Brave", state: "waiting",
                     detail: "Close four duplicate tabs in Brave? The active tab stays open.",
                     updated_ms: now - 300_000, workers: [], action: "answer", choices: ["Deny", "Approve"]),
            WorkItem(id: "voice", revision: "voice-1", title: "Voice shortcuts", source: "Compi", harness: "Claude Code",
                     model: "Opus 4.6", project: "Haste", state: "working", detail: "Running regression tests\nBranch: fix/voice-shortcuts",
                     updated_ms: now - 272_000,
                     workers: [.init(name: "Shortcut bindings", model: "GPT-6.3 Astra", state: "finished", harness: "OMP"),
                               .init(name: "Menu commands", model: "Opus 4.6", state: "finished", harness: "Claude Code"),
                               .init(name: "Regression tests", model: "Kimi K2.5", state: "working", harness: "OpenCode")],
                     action: nil, choices: [],
                     evidence: .init(steps: ["Plan", "Edit", "Test"], passed: 18, failed: 0,
                                     changes: .init(files: 2, added: 36, removed: 11),
                                     files: [.init(name: "Speech.swift", edited: true, added: 24, removed: 8),
                                             .init(name: "hotkey.rs", edited: true, added: 12, removed: 3),
                                             .init(name: "Cargo.toml", edited: false),
                                             .init(name: "README.md", edited: false)])),
            WorkItem(id: "reconnect", revision: "connection-1", title: "Fix reconnects", source: "OMP", harness: "OMP",
                     model: "GPT-6.3 Astra", project: "Compi", state: "working", detail: "Editing retry logic",
                     updated_ms: now - 428_000,
                     workers: [.init(name: "Trace dropped connections", model: "GPT-6.3 Astra", state: "finished", harness: "OMP"),
                               .init(name: "Update retry logic", model: "Kimi K2.5", state: "working", harness: "OpenCode")],
                     action: "stop", choices: [], evidence: .init(steps: ["Read", "Edit"])),
            WorkItem(id: "layout", revision: "layout-3", title: "Review sign-in flow", source: "Compi", harness: "OMP",
                     model: "GPT-6.3 Astra", project: "Compi", state: "finished", detail: "Turn finished",
                     updated_ms: now - 840_000, workers: restore.workers, action: "follow_up", choices: [],
                     evidence: .init(steps: ["Plan", "Build", "Test", "Done"], passed: 42, failed: 0,
                                     changes: .init(files: 2, added: 26, removed: 12))),
            WorkItem(id: "music", revision: "music-1", title: "Playback paused", source: "Haste", harness: "Haste",
                     model: nil, project: "Spotify", state: "finished", detail: "Paused on Mac",
                     updated_ms: now - 1_080_000, workers: [], action: nil, choices: [],
                     evidence: .init(steps: ["Requested", "Started", "Completed"])),
            WorkItem(id: "task", revision: "task-4", title: "Last changes", source: "Haste", harness: "Haste",
                     model: nil, project: nil, state: "unknown", detail: "Request expired",
                     updated_ms: now - 3_600_000, workers: [], action: nil, choices: []),
            WorkItem(id: "idle", revision: "idle-1", title: "Search index", source: "Compi", harness: "OMP",
                     model: nil, project: "Mimir", state: "idle", detail: "Idle",
                     updated_ms: now - 2_400_000, workers: [], action: "follow_up", choices: []),
            pane(1, 1), pane(1, 2), pane(2, 1)
        ], sources: ["Compi", "OMP", "Haste"], unavailable: [], cleanup: true)
    }
}

struct PreviewMenu: View {
    let select: (PreviewScene) -> Void
    let step: PreviewStep?
    let showStep: (WorkItem) -> Void

    private func advance(to stage: PreviewStep) {
        let item = stage.task(at: UInt64(Date.now.timeIntervalSince1970 * 1000))
        showStep(item)
        #if targetEnvironment(simulator)
        if let activity = livePreview {
            let content = liveContent(item)
            Task { await activity.update(content) }
        }
        #endif
    }

    #if targetEnvironment(simulator)
    @State private var liveError: String?
    private typealias PreviewLive = Activity<WorkLiveAttributes>

    private var livePreview: PreviewLive? {
        PreviewLive.activities.first { $0.attributes.scope == "preview" }
    }

    private func liveContent(_ item: WorkItem) -> ActivityContent<WorkLiveAttributes.ContentState> {
        let state = WorkLiveAttributes.ContentState(
            phase: .init(rawValue: item.state) ?? .unavailable, reference: nil,
            steps: item.evidence?.steps.count ?? 0, workers: item.workers.count { $0.state == "working" },
            passed: item.evidence?.passed, failed: item.evidence?.failed, plan: item.isPlan)
        return ActivityContent(state: state, staleDate: Date().addingTimeInterval(300))
    }

    // Exercise the real system widget without a Mac, pairing or push credentials.
    private func toggleLivePreview() {
        if let activity = livePreview {
            Task { await activity.end(nil, dismissalPolicy: .immediate) }
            return
        }
        do {
            _ = try PreviewLive.request(attributes: WorkLiveAttributes(nonce: UUID(), scope: "preview"),
                                        content: liveContent((step ?? .test).task(at: 0)), pushType: nil)
        } catch {
            liveError = error.localizedDescription
        }
    }
    #endif

    var body: some View {
        Menu {
            if let next = step?.next {
                Button("Next: \(next.rawValue)", systemImage: "forward.end") { advance(to: next) }
            } else {
                Button("Start walkthrough", systemImage: "play") { advance(to: .plan) }
            }
            Menu("Task steps", systemImage: "list.number") {
                ForEach(PreviewStep.allCases, id: \.self) { stage in
                    Button(stage.rawValue, systemImage: stage == step ? "checkmark" : "circle") { advance(to: stage) }
                }
            }
            Divider()
            ForEach(PreviewScene.allCases, id: \.self) { scene in
                Button(scene.rawValue) { select(scene) }
                    .accessibilityIdentifier("preview-\(scene.rawValue)")
            }
            #if targetEnvironment(simulator)
            Divider()
            Button("Toggle work Live Activity", action: toggleLivePreview)
            #endif
        } label: {
            Label("Preview", systemImage: "play.rectangle.on.rectangle")
                .labelStyle(.iconOnly)
                .frame(width: 44, height: 44)
                .background(Color.mercury.opacity(0.12), in: .rect(cornerRadius: 15))
        }
        .accessibilityIdentifier("previewMenu")
        #if targetEnvironment(simulator)
        .alert("Live Activity unavailable", isPresented: Binding(get: { liveError != nil }, set: { if !$0 { liveError = nil } })) {
            Button("OK") { liveError = nil }
        } message: {
            Text(liveError ?? "")
        }
        #endif
    }
}
#endif
