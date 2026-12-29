import SwiftUI

extension WorkItem {
    // Native app receipts include lifecycle steps, not a code report.
    var simpleResult: Bool {
        group == .finished && isApp && workers.isEmpty && evidence?.passed == nil && evidence?.artifact == nil
    }
}

struct WorkDetail: View {
    @EnvironmentObject private var remote: Remote
    #if HASTE_PUSH
    @EnvironmentObject private var push: ActivityPush
    #endif
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.accessibilityReduceMotion) private var reduced
    let item: WorkItem
    let machine: String
    let ref: WorkRef
    let locked: Bool
    let compact: Bool
    let select: (WorkRef) -> Void
    enum Surface {
        case home
        case review(start: () -> Void, dismiss: () -> Void)
    }
    let surface: Surface
    let stop: () -> Void
    let newTask: () -> Void
    let runCommand: (String) -> Void
    @State private var expanded: Bool?
    @State private var choice: String?
    @State private var answered: WorkRef?

    private var live: Bool { item.state == "working" }
    private var waiting: Bool { item.state == "waiting" }
    private var current: Bool { item.revision == ref.revision }
    private var canAnswer: Bool { !locked && current && item.operation == .answer && remote.canRespond(ref) }
    private var canDismiss: Bool { !locked && current && remote.canCleanUp }
    private var permission: Bool { item.source == "Haste" && !item.isChoice && canAnswer }
    private var home: Bool {
        if case .home = surface { return true }
        return false
    }

    // The full review puts aggregate counts in the Files disclosure when available.
    private var inlineChanges: WorkEvidence.Changes? {
        if !home && item.evidence?.hasFiles == true { return nil }
        return item.evidence?.changes
    }

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? 13 : 19) {
            if item.simpleResult && !home {
                appResult
            } else {
                if !home {
                    WorkByline(item: item, machine: machine, size: 27)
                    if item.source != "Haste", let project = item.project, project != item.title {
                        Text(verbatim: project).font(.subheadline).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    HStack(alignment: .firstTextBaseline) {
                        Text(item.title).font(.title.bold()).accessibilityAddTraits(.isHeader)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if live && item.updated_ms != 0 {
                            HStack(spacing: 5) {
                                Image(systemName: "clock")
                                WorkTime(item: item)
                            }.font(.subheadline).foregroundStyle(.secondary)
                        }
                    }
                }
                if waiting { decision } else { progress }
                if !home, let evidence = item.evidence, evidence.hasFiles {
                    WorkFiles(evidence: evidence, initiallyExpanded: live && item.workers.isEmpty && item.operation == nil)
                }
                if live { participants }
                if !locked && current && (!home || waiting || live) { controls }
                if !live { participants }
            }
            if !current {
                Label("The session changed. Review the latest update before replying.", systemImage: "arrow.triangle.2.circlepath")
                    .font(.subheadline).foregroundStyle(Color.lilac)
                if !locked {
                    Button("Review update", action: reviewUpdate)
                        .buttonStyle(.glass).accessibilityIdentifier("reviewChange")
                }
            }
            #if HASTE_PUSH
            if !remote.isPC, !locked, current, item.canWatchWorkers {
                if remote.supportsPush, push.enabled {
                    Button("Notify when these workers finish", systemImage: "bell") { remote.watchWorkers(ref) }
                        .buttonStyle(.glass).disabled(remote.busy || remote.pendingWatch != nil)
                        .accessibilityIdentifier("watchWorkers")
                } else {
                    Text("Enable Lock Screen notifications in Settings to be notified when these workers finish.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            if current, live || waiting { WorkLiveControl(ref: ref, locked: locked) }
            #endif
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .animation(reduced ? nil : .smooth(duration: 0.22), value: item.state)
        .onChange(of: item.revision) { _, _ in
            choice = nil
            // Haste IDs name one request, even when the Mac answered it.
            // Agent sessions can start a different turn under the same ID.
            if !locked && !waiting && (answered == ref || item.source == "Haste") {
                reviewUpdate()
            }
            answered = nil
        }
        .onChange(of: item.state) { _, _ in expanded = nil }
        .onChange(of: item.choices) { _, _ in choice = nil }
        .onChange(of: item.detail) { _, _ in choice = nil }
        .onChange(of: ref) { _, _ in choice = nil }
    }

    private func reviewUpdate() {
        guard !locked, let feed = remote.feed, feed.item(ref)?.revision == item.revision else { return }
        select(feed.ref(item))
    }

    private var decision: some View {
        VStack(alignment: .leading, spacing: compact ? 10 : 15) {
            Label(item.progressTitle, systemImage: "questionmark.bubble")
                .font(.subheadline.weight(.semibold)).foregroundStyle(Color.lilac)
            if !item.detail.isEmpty {
                if item.isPlan {
                    PlanText(text: String(item.detail.dropFirst("Plan: ".count)), compact: compact)
                } else if item.isChoice {
                    Text(verbatim: item.detail).font(.body).privacySensitive()
                        .fixedSize(horizontal: false, vertical: true)
                    if current && canAnswer && item.detail.hasPrefix("GitHub device code: ") {
                        Link(destination: URL(string: "https://github.com/login/device")!) {
                            Label("Sign in on GitHub", systemImage: "arrow.up.right.square")
                                .frame(minHeight: 44)
                        }
                        .foregroundStyle(Color.lilac)
                    }
                } else {
                    Text(verbatim: item.detail).font(.title2.weight(.semibold))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            report
            if canAnswer && !permission {
                VStack(spacing: 0) {
                    Divider()
                    ForEach(item.choices.indices, id: \.self) { index in
                        let answer = item.choices[index]
                        let checked = choice == answer
                        Button { choice = answer } label: {
                            HStack(spacing: 14) {
                                Image(systemName: checked ? "circle.inset.filled" : "circle")
                                    .font(.title3).foregroundStyle(checked ? Color.lilac : .porcelain.opacity(0.6))
                                    .accessibilityHidden(true)
                                Text(verbatim: answer).font(.headline).multilineTextAlignment(.leading)
                            }
                            .padding(.vertical, 12).frame(maxWidth: .infinity, minHeight: compact ? 55 : 65, alignment: .leading)
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain).accessibilityIdentifier("choice-\(index)")
                        .accessibilityAddTraits(checked ? .isSelected : [])
                        Divider()
                    }
                }
            }
        }
        .padding(.top, compact ? 4 : 9)
    }

    private var progress: some View {
        VStack(alignment: .leading, spacing: 12) {
            if live {
                let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout(spacing: 10))
                layout {
                    if item.evidence?.passed == nil && inlineChanges == nil { WorkState(state: item.state) }
                    report
                    WorkProgress(item: item).frame(maxWidth: .infinity, alignment: .trailing)
                }
            } else {
                WorkState(state: item.state)
            }
            if !item.detail.isEmpty && item.detail != item.testOutcome && item.detail != item.title {
                let parts = item.detail.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false)
                Text(verbatim: String(parts[0])).font(live ? .subheadline.weight(.medium) : .title3.weight(.semibold))
                    .foregroundStyle(live ? item.tint : Color.porcelain)
                    .fixedSize(horizontal: false, vertical: true)
                if parts.count == 2 {
                    Text(verbatim: String(parts[1])).font(.subheadline).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if !live { report }
            if let url = item.evidence?.pullRequest {
                Link(destination: url) {
                    Label(item.projectLabel ?? "Open PR", systemImage: "arrow.up.right")
                        .font(.callout.weight(.medium)).frame(minHeight: 44)
                }
                .foregroundStyle(Color.lilac).accessibilityIdentifier("openPR")
            }
        }
        .padding(.top, compact ? 4 : 8)
    }

    @ViewBuilder private var report: some View {
        if let evidence = item.evidence {
            VStack(alignment: .leading, spacing: 12) {
                if let changes = inlineChanges {
                    ChangeCounts(changes: changes).font(.callout).accessibilityIdentifier("changes")
                }
                if let passed = evidence.passed, let failed = evidence.failed {
                    let count = failed > 0 ? failed : passed
                    let outcome = failed > 0 ? "failed" : "passed"
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(verbatim: String(count)).font(live ? .largeTitle.bold() : .body.weight(.semibold))
                        Text("\(count == 1 ? "test" : "tests") \(outcome)").font(live ? .headline : .callout)
                        if failed > 0 || !live {
                            Text(failed > 0 ? "\(passed) passed" : "0 failed").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    .monospacedDigit().foregroundStyle(failed > 0 ? Color.workFailed : live ? Color.porcelain : Color.workFinished)
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    @ViewBuilder private var participants: some View {
        if !item.workers.isEmpty {
            Divider()
            DisclosureGroup(isExpanded: Binding(
                get: { expanded ?? (live && item.workers.count > 1) }, set: { expanded = $0 }
            )) {
                ForEach(item.workers.indices, id: \.self) { index in
                    WorkerRow(worker: item.workers[index])
                }
            } label: {
                HStack {
                    Text("Workers").font(.headline)
                    Text(item.workers.count, format: .number).font(.subheadline).foregroundStyle(.secondary)
                }
                .frame(minHeight: 44).contentShape(.rect)
            }
            .accessibilityIdentifier("workers").tint(.lilac)
        }
    }

    private var unavailable: String? {
        if remote.isPC {
            if waiting {
                return item.source == "Compi" ? "Continue in Compi on your PC." : "Review this request on your PC."
            }
            let chat = item.source == "Compi" && item.harness != "Terminal" && (item.state == "idle" || item.state == "finished")
            if !remote.direct && (live || chat) {
                return "View only. Allow Direct work in Haste → Settings → Devices → iPhone access on your PC."
            }
            if chat && item.operation == nil {
                return "This session isn’t accepting follow-ups here. Continue in Compi on your PC."
            }
        }
        guard waiting || live else { return nil }
        if !remote.connected { return "Reconnect to check this task on your \(remote.hostKind)." }
        if !remote.direct {
            return "View only. To respond, allow Direct work in Haste → Settings → Devices → Advanced access on your Mac."
        }
        if waiting, item.source == "Haste", item.operation == nil, remote.reviewPlans == false {
            return "Review this request on your Mac. To review plans here, turn on Review plans in Haste → Settings → Devices on your Mac."
        }
        if waiting && item.operation == nil { return "Continue on your Mac. This request can’t be answered here." }
        guard item.operation != nil, !remote.canRespond(ref), !remote.sendingWork else { return nil }
        if remote.commandBusy && remote.feed?.cleanup != true {
            return "Continue on your \(remote.hostKind). Update Haste on your \(remote.hostKind) to respond while a task is running."
        }
        return "Check the latest status on your \(remote.hostKind) before responding again."
    }

    @ViewBuilder private var controls: some View {
        if let unavailable {
            Label(unavailable, systemImage: remote.hostSymbol)
                .font(.subheadline).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("workUnavailable")
        }
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                dismissButton
                Spacer(minLength: 0)
                actions
            }.fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 8) {
                actions
                dismissButton
            }
        }
    }

    @ViewBuilder private var dismissButton: some View {
        if case .review(_, let dismiss) = surface, canDismiss {
            Button(action: dismiss) {
                Text("Dismiss").frame(minHeight: 46).contentShape(.rect)
            }
            .font(.subheadline.weight(.medium)).foregroundStyle(.secondary).buttonStyle(.plain)
            .accessibilityIdentifier("dismissWork")
            .accessibilityHint("Hide from Activity without stopping the task or answering a question")
        }
    }

    private func answer(_ text: String) {
        if remote.respond(ref, action: .answer, text: text) { answered = ref }
    }

    @ViewBuilder private var actions: some View {
        if remote.canRespond(ref) {
            switch item.operation {
            case .answer where permission:
                let buttons = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 8))
                buttons {
                    ForEach(item.choices.indices, id: \.self) { index in
                        let text = item.choices[index]
                        let accept = index == 1
                        Button { answer(text) } label: {
                            if item.isPlan {
                                Label(accept ? "Accept" : "Decline", systemImage: accept ? "checkmark" : "xmark")
                            } else {
                                Text(verbatim: text)
                            }
                        }
                        .buttonStyle(TaskButtonStyle(primary: accept))
                        .accessibilityHint(item.isPlan ? (accept ? "Run this plan on your Mac" : "Cancel this plan") : "")
                        .accessibilityIdentifier(accept ? "approveWork" : "declineWork")
                    }
                }
            case .answer:
                Button(item.isChoice ? "Continue" : "Send answer", systemImage: item.isChoice ? "checkmark" : "paperplane.fill") {
                    if let choice { answer(choice) }
                }
                .buttonStyle(TaskButtonStyle(primary: true)).disabled(choice == nil)
                .accessibilityIdentifier("sendAnswer")
            case .stop:
                Button("Stop task", systemImage: "stop.fill", action: stop)
                    .buttonStyle(TaskButtonStyle()).accessibilityIdentifier("stopWork")
            case .followUp:
                if case .review(let start, _) = surface {
                    Button("Follow up", systemImage: "arrowshape.turn.up.left", action: start)
                        .buttonStyle(TaskButtonStyle(primary: true)).accessibilityIdentifier("followUp")
                }
            default: EmptyView()
            }
        }
    }

    private var appResult: some View {
        VStack(spacing: 12) {
            SessionIcon(item: item, size: 82)
            Text(item.title).font(.title.bold()).padding(.top, 10).accessibilityAddTraits(.isHeader)
            Text("\(item.origin) · \(machine)").foregroundStyle(.secondary)
            if !item.detail.isEmpty, item.detail != item.title { Text(item.detail).font(.callout) }
            if item.state != "finished" { WorkState(state: item.state) }
            if !locked && current {
                let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 10)) : AnyLayout(HStackLayout(spacing: 10))
                layout {
                    if case .review(_, let dismiss) = surface, canDismiss {
                        Button("Dismiss", action: dismiss).buttonStyle(TaskButtonStyle()).accessibilityIdentifier("dismissWork")
                    }
                    if item.state == "finished", remote.expanded, let player = item.project,
                       remote.snapshot?.apps.contains(where: { $0.playerName == player }) == true {
                        PlaybackAction(player: player, runCommand: runCommand)
                    } else {
                        Button("New task", action: newTask).buttonStyle(TaskButtonStyle(primary: true))
                    }
                }.padding(.top, 14)
            }
        }
        .multilineTextAlignment(.center).frame(maxWidth: .infinity)
    }
}

private struct PlanText: View {
    let text: String
    let compact: Bool

    var body: some View {
        let lines = text.split(whereSeparator: \.isNewline)
        VStack(alignment: .leading, spacing: 0) {
            if let first = lines.first {
                Text(verbatim: String(first)).font(.title2.weight(.semibold)).padding(.bottom, 10)
            }
            ForEach(lines.indices.dropFirst(), id: \.self) { index in
                Divider()
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Image(systemName: "list.bullet").foregroundStyle(.secondary).accessibilityHidden(true)
                    Text(verbatim: String(lines[index])).font(.callout)
                }
                .padding(.vertical, compact ? 10 : 14).frame(minHeight: compact ? 52 : 60)
            }
            if lines.count > 1 { Divider() }
        }.fixedSize(horizontal: false, vertical: true)
    }
}

private struct PlaybackAction: View {
    @EnvironmentObject private var remote: Remote
    let player: String
    let runCommand: (String) -> Void

    var body: some View {
        ZStack {
            if let track = remote.tracks[player] {
                let action = track.playing ? "Pause" : "Resume"
                Button(action, systemImage: track.playing ? "pause.fill" : "play.fill") {
                    guard remote.expanded, remote.tracks[player]?.playing == track.playing else { return }
                    runCommand("\(action) \(player)")
                }
                .buttonStyle(TaskButtonStyle(primary: true)).disabled(remote.busy)
            }
        }
        .onAppear { remote.showPlayer(player, visible: true) }
        .onDisappear { remote.showPlayer(player, visible: false) }
    }
}

struct TaskButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    var primary = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout.weight(.semibold))
            .foregroundStyle(primary ? Color.obsidian : .porcelain)
            .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 46)
            .background(primary ? Color.lilac : Color.workSurface, in: .rect(cornerRadius: 14))
            .opacity(!enabled ? 0.4 : configuration.isPressed ? 0.7 : 1)
    }
}
