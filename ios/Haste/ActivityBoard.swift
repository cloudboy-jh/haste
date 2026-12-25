import SwiftUI

struct ActivityBoard<Tools: View, Dock: View>: View {
    @EnvironmentObject private var remote: Remote
    let wide: Bool
    let locked: Bool
    @Binding var selected: WorkRef?
    let machines: Bool
    @Binding var followUp: WorkDraft?
    let openRemote: (RemoteSection) -> Void
    @ViewBuilder let tools: () -> Tools
    @ViewBuilder let dock: () -> Dock
    @State private var listPosition: String?

    private var machine: String { remote.computer ?? "Mac" }
    private var hasActivity: Bool {
        guard remote.connected, remote.activityAccess == true, let feed = remote.feed else { return false }
        return (remote.workGroups[.idle]?.count ?? 0) < feed.items.count
    }
    private var split: Bool { wide && !machines && selected != nil && hasActivity }

    var body: some View {
        GeometryReader { proxy in
            HStack(spacing: 0) {
                if split {
                    index.frame(width: min(360, proxy.size.width * 0.41))
                    Divider()
                }
                // Keep the review and its choice in the same view across a fold.
                VStack(spacing: 0) {
                    if let selected, machines || hasActivity {
                        detail(selected)
                    } else {
                        index
                    }
                    dock()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .onChange(of: machines) { _, _ in listPosition = nil }
        .privacySensitive()
    }

    private var index: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                Text(machines ? "Machines" : "Activity")
                    .font(split ? .title.bold() : .largeTitle.bold()).lineLimit(1).minimumScaleFactor(0.65)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                tools()
            }
            .padding(.horizontal, split ? 14 : 20).padding(.vertical, 8)
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if machines {
                        MachineControls(machine: machine, wide: wide, openRemote: openRemote)
                    }
                    if !remote.connected {
                        VStack(spacing: 16) {
                            if !machines {
                                Image(systemName: "laptopcomputer")
                                    .font(.largeTitle).foregroundStyle(.secondary).accessibilityHidden(true)
                                Text(machine).font(.title3.bold())
                                Text(remote.notice ?? "Reconnect to see the latest work.")
                                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
                                    .frame(maxWidth: 370)
                            }
                            Button("Reconnect", systemImage: "arrow.clockwise", action: remote.reconnect)
                                .buttonStyle(.glass).accessibilityIdentifier("reconnect")
                        }
                        .frame(maxWidth: .infinity)
                    } else if remote.activityAccess != true {
                        emptyState("View Activity is off", message: remote.activityAccess == nil ? "Update Haste on your Mac to share Activity." : "On your Mac, open Haste → Settings → iPhone and allow View Activity.")
                    } else if let feed = remote.feed {
                        if machines {
                            sessions(feed)
                        } else {
                            activity(feed)
                        }
                        if !feed.unavailable.isEmpty {
                            Label("Unavailable: \(feed.unavailable.joined(separator: ", "))", systemImage: "exclamationmark.circle")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                    } else if let error = remote.feedError {
                        Notice(message: error)
                    } else {
                        ProgressView(machines ? "Checking sessions…" : "Checking Activity…").frame(maxWidth: .infinity)
                    }
                }
                .frame(maxWidth: 820, alignment: .leading)
                .padding(.horizontal, split ? 10 : 16).padding(.top, 8).padding(.bottom, 22)
            }
            .defaultScrollAnchor(!machines && !hasActivity ? .center : .top, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
            .scrollPosition(id: $listPosition)
            .disabled(locked)
            .accessibilityIdentifier(machines ? "machineList" : "activityList")
        }
    }

    @ViewBuilder private func activity(_ feed: WorkFeed) -> some View {
        let groups = remote.workGroups
        if (groups[.idle]?.count ?? 0) == feed.items.count {
            emptyState("Nothing active", message: "Idle sessions are in Machines.")
        }
        ForEach(WorkItem.Group.allCases, id: \.self) { group in
            if group != .idle, let items = groups[group] {
                VStack(alignment: .leading, spacing: 9) {
                    groupHeader(group.rawValue, count: items.count, attention: group == .needsYou)
                    LazyVStack(spacing: 7) {
                        ForEach(items) { item in
                            let ref = item.ref(on: feed.machine)
                            let current = selected?.machine == feed.machine && selected?.id == item.id
                            Button { if !current { selected = ref } } label: {
                                WorkRow(item: item, compact: split, selected: current)
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(current ? .isSelected : [])
                            .accessibilityIdentifier("work-\(item.id)")
                        }
                    }.scrollTargetLayout()
                }
            }
        }
    }

    @ViewBuilder private func sessions(_ feed: WorkFeed) -> some View {
        // Only the Activity adapters identify sessions. An app in the Mac
        // snapshot is not a terminal, and a Haste receipt is not a live agent.
        let groups = Dictionary(grouping: feed.items.lazy.filter { $0.source != "Haste" }, by: \.sessionKind)
        if groups.isEmpty {
            emptyState("No shared sessions", message: "Connected terminals and agent sessions will appear here.")
        }
        ForEach(SessionKind.allCases, id: \.self) { kind in
            if let items = groups[kind] {
                VStack(alignment: .leading, spacing: 9) {
                    groupHeader(kind.rawValue, count: items.count)
                    LazyVGrid(columns: [GridItem(wide ? .adaptive(minimum: 298) : .flexible(), spacing: 8)], spacing: 8) {
                        ForEach(items) { item in
                            Button { selected = item.ref(on: feed.machine) } label: {
                                SessionRow(item: item)
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("work-\(item.id)")
                        }
                    }.scrollTargetLayout()
                }
            }
        }
    }

    private func groupHeader(_ title: String, count: Int, attention: Bool = false) -> some View {
        HStack(spacing: 8) {
            Text(title).font(.headline)
            Text(count, format: .number).font(.caption.monospacedDigit().bold())
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(.white.opacity(0.075), in: .capsule)
        }
        .foregroundStyle(attention ? Color.lilac : .porcelain.opacity(0.85))
        .padding(.horizontal, 4).accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }

    private func emptyState(_ title: String, message: String) -> some View {
        VStack(spacing: 8) {
            Text(title).font(.headline)
            Text(message).font(.subheadline).foregroundStyle(.secondary)
        }.multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 20)
    }

    private func detail(_ ref: WorkRef) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                Button(machines ? "Back to Machines" : "Back to Activity", systemImage: "chevron.left") { selected = nil }
                    .buttonStyle(HeaderButtonStyle()).accessibilityIdentifier("backToActivity").disabled(locked)
                Spacer(minLength: 0)
                Text(machines ? "Session" : "Review").font(.headline)
                Spacer(minLength: 0)
                if split { Color.clear.frame(width: 44, height: 44) }
                else { tools() }
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
            ScrollView {
                if let item = remote.feed?.item(ref) {
                    WorkDetail(item: item, machine: machine, ref: ref, locked: locked,
                               select: { selected = $0 }, start: { followUp = WorkDraft(ref: ref) })
                        .id(ref.id).frame(maxWidth: 610)
                        .padding(.horizontal, 20).padding(.vertical, 12)
                } else {
                    emptyState("Work unavailable", message: remote.connected ? "This item is no longer shared. Check the original session on your Mac." : "Reconnect to check the original session.")
                        .padding()
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            .accessibilityIdentifier("workDetail")
        }
    }
}

private struct MachineControls: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let machine: String
    let wide: Bool
    let openRemote: (RemoteSection) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                Image(systemName: "laptopcomputer").font(.title).foregroundStyle(Color.lilac)
                    .frame(width: 50, height: 50).background(Color.lilac.opacity(0.09), in: .rect(cornerRadius: 15))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(machine).font(.title3.bold()).accessibilityAddTraits(.isHeader)
                    HStack(spacing: 6) {
                        Circle().frame(width: 7, height: 7)
                        Text(remote.connected ? "Connected" : "Disconnected")
                            .font(.subheadline.weight(.medium)).accessibilityIdentifier("connection")
                    }.foregroundStyle(remote.connected ? Color.mint : .orange)
                }
            }
            if remote.connected {
                if remote.expanded {
                    ComputerOverview(wide: wide, section: Binding(get: { .remote }, set: openRemote))
                } else {
                    Text("To see running apps, displays and tasks, turn on Remote controls in Haste → Settings → iPhone on your Mac.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                if remote.expanded || remote.apps {
                    Button { openRemote(.apps) } label: {
                        HStack(spacing: 8) {
                            if remote.expanded, remote.snapshotError == nil, let snapshot = remote.snapshot {
                                let groups = snapshot.appGroups
                                Text("Running apps").font(.subheadline.weight(.semibold))
                                Text("\(snapshot.truncated ? "≥" : "")\(groups.count)")
                                    .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                                Spacer(minLength: 0)
                                if !typeSize.isAccessibilitySize {
                                    HStack(spacing: -5) {
                                        ForEach(groups.prefix(wide ? 8 : 4)) { group in
                                            AppIcon(app: group.app, size: 28)
                                        }
                                    }.accessibilityHidden(true)
                                }
                            } else {
                                Label(remote.expanded ? "Apps" : "Control an app by name", systemImage: "square.grid.2x2")
                                Spacer()
                            }
                            Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 44).contentShape(.rect)
                    }
                    .buttonStyle(.plain).accessibilityIdentifier("machine-apps")
                }
                Button { openRemote(.remote) } label: {
                    Label("Remote controls", systemImage: "slider.horizontal.3").frame(maxWidth: .infinity)
                }
                .buttonStyle(.glass).font(.subheadline.weight(.semibold)).controlSize(.large)
                .accessibilityIdentifier("machine-remote")
            } else {
                if let last = remote.lastContact {
                    Text("Last contact: \(Text(last, style: .relative)) ago").font(.footnote).foregroundStyle(.secondary)
                }
                if let notice = remote.notice { Notice(message: notice) }
            }
        }
        .padding(16).frame(maxWidth: .infinity, alignment: .leading)
        .background(.white.opacity(0.055), in: .rect(cornerRadius: 23))
        .overlay { RoundedRectangle(cornerRadius: 23).strokeBorder(.white.opacity(0.08)) }
    }
}

private enum SessionKind: String, CaseIterable {
    case terminals = "Connected terminals"
    case agents = "Agent sessions"
}

private extension WorkItem {
    var sessionKind: SessionKind {
        // OMP is a standalone terminal only when it is the source. Compi
        // can host both an OMP chat and a terminal with an identified agent.
        if source == "OMP" || harness == "Terminal" { return .terminals }
        if source == "Compi", updated_ms == 0, title.hasPrefix("Terminal · Session ") { return .terminals }
        return .agents
    }
}

private struct SessionRow: View {
    let item: WorkItem

    var body: some View {
        HStack(spacing: 11) {
            HarnessTile(item: item)
            VStack(alignment: .leading, spacing: 5) {
                Text(item.title).font(.subheadline.weight(.semibold)).lineLimit(2)
                Text(item.project.map { "\(item.identity) · \($0)" } ?? item.identity)
                    .font(.caption).foregroundStyle(.secondary).lineLimit(2)
                WorkState(state: item.state)
            }
            Spacer(minLength: 0)
            Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.leading).padding(13)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(.white.opacity(0.05), in: .rect(cornerRadius: 17))
        .contentShape(.rect).accessibilityElement(children: .combine)
    }
}

private struct WorkRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let item: WorkItem
    let compact, selected: Bool

    private var attention: Bool { item.group == .needsYou }
    private var accent: Color { item.state == "failed" ? .orange : .lilac }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 18)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                HarnessTile(item: item, size: compact ? 32 : 38)
                VStack(alignment: .leading, spacing: 3) {
                    Text(item.identity).font(.caption.weight(.semibold)).foregroundStyle(.secondary).lineLimit(2)
                    Text(item.title).font(.headline).lineLimit(2)
                }
                Spacer(minLength: 0)
                if !compact && !typeSize.isAccessibilitySize {
                    WorkTime(item: item).font(.caption).foregroundStyle(.secondary).layoutPriority(1)
                }
            }
            if !item.detail.isEmpty {
                Text(item.detail)
                    .font(attention ? .body.weight(.medium) : .subheadline)
                    .foregroundStyle(Color.porcelain.opacity(attention ? 1 : 0.74))
                    .lineLimit(attention ? 4 : 2)
            }
            HStack(spacing: 6) {
                WorkState(state: item.state)
                Spacer(minLength: 0)
                if typeSize.isAccessibilitySize {
                    WorkTime(item: item).font(.caption).foregroundStyle(.secondary).minimumScaleFactor(0.65)
                } else if compact {
                    WorkTime(item: item).font(.caption).foregroundStyle(.secondary)
                } else if attention || item.operation == .followUp {
                    Text(item.operation == .followUp ? "Follow up" : "Review")
                        .font(.subheadline.weight(.semibold)).foregroundStyle(attention ? accent : .porcelain)
                }
                if !compact { Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary) }
            }
        }
        .multilineTextAlignment(.leading).padding(compact ? 12 : 15)
        .background(shape.fill(selected || attention ? accent.opacity(selected ? 0.15 : 0.075) : .white.opacity(0.045)))
        .overlay { shape.strokeBorder(selected ? accent.opacity(0.62) : attention ? accent.opacity(0.22) : .white.opacity(0.055)) }
        .contentShape(shape).accessibilityElement(children: .combine)
    }
}

private struct WorkDetail: View {
    @EnvironmentObject private var remote: Remote
    #if HASTE_PUSH
    @EnvironmentObject private var push: ActivityPush
    #endif
    let item: WorkItem
    let machine: String
    let ref: WorkRef
    let locked: Bool
    let select: (WorkRef) -> Void
    let start: () -> Void
    @State private var choice: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                HarnessTile(item: item, size: 46)
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.identity).font(.headline)
                    Label(machine, systemImage: "laptopcomputer").font(.subheadline).foregroundStyle(.secondary)
                }
            }
            VStack(alignment: .leading, spacing: 8) {
                Text(item.title).font(.title.bold()).accessibilityAddTraits(.isHeader)
                HStack {
                    WorkState(state: item.state)
                    Spacer()
                    WorkTime(item: item).foregroundStyle(.secondary).font(.footnote)
                }
            }
            if !item.detail.isEmpty {
                Text(item.detail).font(item.operation == .answer ? .title3.weight(.medium) : .body)
                    .foregroundStyle(Color.porcelain.opacity(item.operation == .answer ? 1 : 0.82))
            }
            if item.revision != ref.revision {
                Label("The session changed. Review the latest update before replying.", systemImage: "arrow.triangle.2.circlepath")
                    .font(.subheadline).foregroundStyle(Color.lilac)
                if !locked {
                    Button("Review update") { choice = nil; select(item.ref(on: ref.machine)) }
                        .buttonStyle(.glass).accessibilityIdentifier("reviewChange")
                }
            } else if !locked, item.source != "Haste" {
                controls
            }
            if item.project != nil || item.model != nil || !item.workers.isEmpty {
                Divider()
                VStack(alignment: .leading, spacing: 10) {
                    if let project = item.project { Label(project, systemImage: "folder") }
                    if let model = item.model { Label(model, systemImage: "cpu") }
                }.font(.subheadline).foregroundStyle(.secondary)
            }
            if !item.workers.isEmpty {
                DisclosureGroup("Workers · \(item.workers.count)") {
                    ForEach(item.workers.indices, id: \.self) { index in
                        let worker = item.workers[index]
                        HStack {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(worker.name).font(.subheadline.weight(.medium))
                                if let model = worker.model { Text(model).font(.caption).foregroundStyle(.secondary) }
                            }
                            Spacer()
                            WorkState(state: worker.state)
                        }.padding(.vertical, 6)
                    }
                }.font(.headline).accessibilityIdentifier("workers")
                #if HASTE_PUSH
                if !locked, item.revision == ref.revision, item.canWatchWorkers {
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
                #endif
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onChange(of: item.revision) { _, _ in choice = nil }
        .onChange(of: item.choices) { _, _ in choice = nil }
    }

    @ViewBuilder private var controls: some View {
        if !remote.direct {
            Text("View only. Allow Direct work in Haste → Settings → iPhone on your Mac to reply in supported sessions.")
                .font(.subheadline).foregroundStyle(.secondary)
        } else if let operation = item.operation, remote.canRespond(ref) {
            if operation == .answer {
                VStack(spacing: 8) {
                    ForEach(item.choices.indices, id: \.self) { index in
                        let answer = item.choices[index]
                        let checked = choice == answer
                        Button { choice = answer } label: {
                            HStack(spacing: 12) {
                                Image(systemName: checked ? "checkmark.circle.fill" : "circle")
                                    .foregroundStyle(checked ? Color.lilac : .porcelain.opacity(0.5))
                                Text(verbatim: answer).multilineTextAlignment(.leading)
                                Spacer()
                            }
                            .padding(14)
                            .background(checked ? Color.lilac.opacity(0.12) : .white.opacity(0.055), in: .rect(cornerRadius: 15))
                            .overlay { RoundedRectangle(cornerRadius: 15).strokeBorder(checked ? Color.lilac.opacity(0.55) : .clear) }
                        }
                        .buttonStyle(.plain).accessibilityIdentifier("choice-\(index)")
                        .accessibilityAddTraits(checked ? .isSelected : [])
                    }
                }
                Button {
                    guard let choice else { return }
                    remote.respond(ref, action: .answer, text: choice)
                } label: {
                    Label("Send answer", systemImage: "arrow.up").frame(maxWidth: .infinity)
                }
                .foregroundStyle(Color.obsidian).tint(Color.lilac)
                .buttonStyle(.glassProminent).controlSize(.large).disabled(choice == nil)
                .accessibilityIdentifier("sendAnswer")
            } else {
                Button(action: start) {
                    Label("Follow up", systemImage: "arrowshape.turn.up.left").frame(maxWidth: .infinity)
                }
                .foregroundStyle(Color.obsidian).tint(Color.lilac)
                .buttonStyle(.glassProminent).controlSize(.large).accessibilityIdentifier("followUp")
            }
        } else if item.operation == nil {
            Label("Continue in \(item.source) on your Mac.", systemImage: "laptopcomputer")
                .font(.subheadline).foregroundStyle(.secondary)
        }
    }
}

struct WorkTime: View {
    let item: WorkItem

    var body: some View {
        if item.updated_ms != 0 {
            let date = Date(timeIntervalSince1970: Double(item.updated_ms) / 1000)
            TimelineView(.everyMinute) { context in
                if abs(context.date.timeIntervalSince(date)) < 60 {
                    Text("Now")
                } else {
                    Text(date.formatted(.relative(presentation: .numeric, unitsStyle: .abbreviated)))
                }
            }
            .monospacedDigit().lineLimit(1)
            .accessibilityLabel("Updated \(date.formatted(date: .abbreviated, time: .shortened))")
        }
    }
}

struct WorkState: View {
    let state: String
    private var appearance: (String, Color) {
        switch state {
        case "waiting": ("questionmark.circle.fill", .lilac)
        case "working": ("waveform", .lilac)
        case "finished": ("checkmark.circle", .mint)
        case "failed": ("exclamationmark.circle.fill", .orange)
        case "cancelled": ("stop.circle", .porcelain.opacity(0.7))
        case "idle": ("pause.circle", .porcelain.opacity(0.7))
        default: ("questionmark.circle", .porcelain.opacity(0.7))
        }
    }
    var body: some View {
        Label(state.capitalized, systemImage: appearance.0)
            .font(.footnote.weight(.semibold)).foregroundStyle(appearance.1)
    }
}

struct HarnessTile: View {
    let item: WorkItem
    var size: CGFloat = 38

    var body: some View {
        let tile = RoundedRectangle(cornerRadius: size * 0.3, style: .continuous)
        ZStack {
            tile.fill(.linearGradient(colors: [.white.opacity(0.11), .black.opacity(0.2)], startPoint: .topLeading, endPoint: .bottomTrailing))
                .overlay { tile.strokeBorder(.white.opacity(0.13)) }
            switch item.harness {
            case "OMP":
                // Swept crossbar and curved legs stay distinct even on a small card.
                Path { path in
                    path.move(to: CGPoint(x: 0.18, y: 0.4))
                    path.addQuadCurve(to: CGPoint(x: 0.38, y: 0.29), control: CGPoint(x: 0.23, y: 0.29))
                    path.addLine(to: CGPoint(x: 0.82, y: 0.29))
                    path.move(to: CGPoint(x: 0.42, y: 0.32))
                    path.addQuadCurve(to: CGPoint(x: 0.3, y: 0.76), control: CGPoint(x: 0.4, y: 0.62))
                    path.move(to: CGPoint(x: 0.65, y: 0.32))
                    path.addQuadCurve(to: CGPoint(x: 0.77, y: 0.71), control: CGPoint(x: 0.54, y: 0.86))
                }
                .applying(.init(scaleX: size, y: size))
                .stroke(.linearGradient(colors: [.pink, .lilac, .cyan], startPoint: .leading, endPoint: .trailing),
                        style: StrokeStyle(lineWidth: size * 0.115, lineCap: .round))
            case "Haste": Image("Hare").resizable().scaledToFit()
            case "Claude Code": Image(systemName: "asterisk").foregroundStyle(.orange)
            case "Codex": Image(systemName: "chevron.left.forwardslash.chevron.right").foregroundStyle(.cyan)
            case "OpenCode": Image(systemName: "square.bottomthird.inset.filled")
            case "Pi": Text("π").font(.system(size: size * 0.72, weight: .bold, design: .rounded))
            case "Terminal": Image(systemName: "terminal")
            default: Image(systemName: "cpu")
            }
        }
        .font(.system(size: size * 0.49, weight: .semibold))
        .frame(width: size, height: size).accessibilityHidden(true)
    }
}

extension WorkItem {
    var identity: String {
        if source == "OMP" { return "OMP · Terminal" }
        return harness == source || harness.isEmpty ? source : "\(harness) · \(source)"
    }
}

extension Color {
    static let lilac = Color(red: 0.81, green: 0.77, blue: 1.0)
}
