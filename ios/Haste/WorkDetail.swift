import SwiftUI

struct WorkDetail: View {
    @EnvironmentObject private var remote: Remote
    #if HASTE_PUSH
    @EnvironmentObject private var push: ActivityPush
    #endif
    @Environment(\.dynamicTypeSize) private var typeSize
    let item: WorkItem
    let machine: String
    let ref: WorkRef
    let locked: Bool
    let select: (WorkRef) -> Void
    let start: () -> Void
    @State private var stopping: WorkRef?
    @State private var expanded: Bool?

    private var live: Bool { item.state == "working" }
    private var current: Bool { item.revision == ref.revision }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            WorkByline(item: item, machine: machine, trailing: .time)
            Text(item.title).font(.title2.bold()).accessibilityAddTraits(.isHeader)
            summary
            if live { participants }
            if !current && item.state != "cancelled" {
                Label("The session changed. Review the latest update before replying.", systemImage: "arrow.triangle.2.circlepath")
                    .font(.subheadline).foregroundStyle(Color.lilac)
                if !locked {
                    Button("Review update") { select(item.ref(on: ref.machine)) }
                        .buttonStyle(.glass).accessibilityIdentifier("reviewChange")
                }
            } else if !locked, item.source != "Haste", item.state != "cancelled" {
                controls
            }
            if !live { participants }
            #if HASTE_PUSH
            if !locked, current, item.canWatchWorkers {
                if remote.supportsPush, push.enabled {
                    Button("Notify when these workers finish", systemImage: "bell") {
                        remote.watchWorkers(ref)
                    }
                    .buttonStyle(.glass)
                    .disabled(remote.busy || remote.pendingWatch != nil)
                    .accessibilityIdentifier("watchWorkers")
                } else {
                    Text("Enable Lock Screen notifications in Settings to be notified when these workers finish.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            if current, live || item.state == "waiting" {
                WorkLiveControl(ref: ref, locked: locked)
            }
            #endif
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .onChange(of: item.revision) { _, _ in stopping = nil }
        .onChange(of: item.state) { _, _ in expanded = nil }
        .alert("Stop this turn in \(item.harness) on \(machine)?", isPresented: Binding(
            get: { stopping != nil }, set: { if !$0 { stopping = nil } }
        ), presenting: stopping) { target in
            Button("Stop turn", role: .destructive) {
                guard !locked, target == ref else { return }
                remote.respond(target, action: .stop, text: "stop")
            }
            Button("Cancel", role: .cancel) {}
        }
    }

    @ViewBuilder private var summary: some View {
        if live {
            VStack(alignment: .leading, spacing: 8) {
                let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout(spacing: 12))
                layout {
                    if item.evidence?.passed != nil {
                        report
                    } else {
                        WorkState(state: item.state)
                    }
                    WorkProgress(item: item).frame(maxWidth: .infinity, alignment: .trailing)
                }
                if !item.detail.isEmpty, item.detail != item.testOutcome {
                    Text(item.detail).font(.subheadline.weight(.medium)).foregroundStyle(item.tint)
                }
            }
        } else {
            if !item.detail.isEmpty {
                Text(item.detail).font(item.state == "waiting" ? .title3.weight(.semibold) : .body)
            }
            HStack {
                if item.state != "waiting" || item.detail.isEmpty { WorkState(state: item.state) }
                if item.detail != item.testOutcome {
                    report
                } else if let passed = item.evidence?.passed, (item.evidence?.failed ?? 0) > 0 {
                    Text("\(passed) passed").font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
    }

    @ViewBuilder private var report: some View {
        if let evidence = item.evidence, let passed = evidence.passed, let failed = evidence.failed {
            TestReport(passed: passed, failed: failed, live: live)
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
                    Spacer(minLength: 4)
                    let finished = item.workers.count { $0.state == "finished" }
                    Text("\(finished) of \(item.workers.count) finished").font(.footnote).foregroundStyle(.secondary)
                }
                .frame(minHeight: 44).contentShape(.rect)
            }
            .accessibilityIdentifier("workers").tint(.lilac)
        }
    }

    @ViewBuilder private var controls: some View {
        let operation = item.operation
        if !remote.direct {
            Text("View only. Allow Direct work in Haste → Settings → iPhone on your Mac to reply in supported sessions.")
                .font(.subheadline).foregroundStyle(.secondary)
        } else if operation == nil {
            Label("Continue in \(item.source) on your Mac.", systemImage: "laptopcomputer")
                .font(.subheadline).foregroundStyle(.secondary)
        }
        let canRespond = remote.direct && remote.canRespond(ref)
        if canRespond, operation == .answer {
            WorkAnswers(item: item, ref: ref)
        }
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout(spacing: 10))
        layout {
            if let url = item.evidence?.pullRequest {
                Link(destination: url) {
                    Label(item.projectLabel ?? "Open PR", systemImage: "arrow.up.right")
                        .font(.subheadline).frame(minHeight: 44)
                }
                .foregroundStyle(.secondary).accessibilityIdentifier("openPR")
            }
            if canRespond {
                if operation == .stop {
                    Button(role: .destructive) { stopping = ref } label: {
                        Label("Stop task", systemImage: "stop.fill")
                    }
                    .buttonStyle(.bordered).accessibilityIdentifier("stopWork")
                } else if operation == .followUp {
                    Button(action: start) {
                        Label("Follow up", systemImage: "arrowshape.turn.up.left").frame(maxWidth: .infinity)
                    }
                    .foregroundStyle(Color.obsidian).tint(Color.lilac)
                    .buttonStyle(.borderedProminent).accessibilityIdentifier("followUp")
                }
            }
        }
        .font(.subheadline.weight(.semibold)).controlSize(.large).buttonBorderShape(.roundedRectangle(radius: 12))
    }
}

struct WorkAnswers: View {
    @EnvironmentObject private var remote: Remote
    let item: WorkItem
    let ref: WorkRef
    @State private var choice: String?

    var body: some View {
        VStack(spacing: 0) {
            ForEach(item.choices.indices, id: \.self) { index in
                let answer = item.choices[index]
                let checked = choice == answer
                Button { choice = answer } label: {
                    HStack(spacing: 12) {
                        Image(systemName: checked ? "checkmark.circle.fill" : "circle")
                            .font(.title3).foregroundStyle(checked ? Color.lilac : .porcelain.opacity(0.55))
                            .accessibilityHidden(true)
                        Text(verbatim: answer).font(.headline).multilineTextAlignment(.leading)
                    }
                    .padding(.vertical, 8).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityIdentifier("choice-\(index)")
                .accessibilityAddTraits(checked ? .isSelected : [])
            }
            Button {
                guard let choice else { return }
                remote.respond(ref, action: .answer, text: choice)
            } label: {
                Label("Send answer", systemImage: "paperplane.fill").frame(maxWidth: .infinity)
            }
            .font(.subheadline.weight(.semibold)).controlSize(.large)
            .foregroundStyle(Color.obsidian).tint(Color.lilac)
            .buttonStyle(.borderedProminent).disabled(choice == nil)
            .accessibilityIdentifier("sendAnswer")
            .padding(.top, 10)
        }
        .onChange(of: ref) { _, _ in choice = nil }
        .onChange(of: item.choices) { _, _ in choice = nil }
        .onChange(of: item.detail) { _, _ in choice = nil }
    }
}

private struct TestReport: View {
    let passed: Int
    let failed: Int
    let live: Bool

    var body: some View {
        let count = failed > 0 ? failed : passed
        let outcome = failed > 0 ? "failed" : "passed"
        VStack(alignment: .leading, spacing: 4) {
            let number = Text(verbatim: String(count)).font(live ? .largeTitle.bold() : .subheadline)
            Text("\(number) \(count == 1 ? "test" : "tests") \(outcome)")
                .font(live ? .headline : .subheadline).monospacedDigit()
                .foregroundStyle(failed > 0 ? Color.workFailed : Color.porcelain.opacity(live ? 0.95 : 0.7))
            if failed > 0 {
                Text("\(passed) passed").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
