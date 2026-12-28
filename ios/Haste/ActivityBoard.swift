import SwiftUI

struct ActivityQuery: Equatable {
    enum Kind: String, CaseIterable { case all = "All", code = "Code", apps = "Apps" }
    var kind = Kind.all
    var pairingID: UUID?
    var search = ""
    var searching = false

    func matches(_ item: WorkItem) -> Bool {
        guard kind == .all || (kind == .apps) == item.isApp else { return false }
        return search.isEmpty || item.title.localizedCaseInsensitiveContains(search) ||
            item.origin.localizedCaseInsensitiveContains(search) || item.harness.localizedCaseInsensitiveContains(search) ||
            item.progressTitle.localizedCaseInsensitiveContains(search) || item.detail.localizedCaseInsensitiveContains(search)
    }
}

struct ActivityBoard<Tools: View>: View {
    @EnvironmentObject private var fleet: MachineFleet
    @Environment(\.accessibilityReduceMotion) private var reduced
    let compact: Bool
    let locked: Bool
    @Binding var query: ActivityQuery
    @Binding var selected: WorkRef?
    @Binding var listPosition: MachineTask.ID?
    @ViewBuilder let tools: () -> Tools
    @FocusState private var searching: Bool
    @State private var clearing: Clearing?

    private struct Clearing {
        let remote: Remote
        let items: [WorkItem]
        let machine: String
    }

    private typealias Row = MachineTask

    private var filter: Remote? {
        fleet.machines.first { $0.pairingID == query.pairingID }
    }

    private func name(_ remote: Remote) -> String { fleet.displayName(remote) }

    private var filters: some View {
        Menu {
            if fleet.machines.count > 1 {
                Picker("Machine", selection: $query.pairingID) {
                    Text("All machines").tag(UUID?.none)
                    ForEach(fleet.machines, id: \.pairingID) { remote in
                        Text(name(remote)).tag(Optional(remote.pairingID))
                    }
                }
                Divider()
            }
            Picker("Show activity", selection: $query.kind) {
                ForEach(ActivityQuery.Kind.allCases, id: \.self) { kind in
                    Text(kind.rawValue).tag(kind)
                }
            }
        } label: {
            if fleet.machines.count > 1 {
                HStack(spacing: 5) {
                    Text(filter.map(name) ?? "All machines").lineLimit(1).truncationMode(.middle)
                    Image(systemName: "chevron.down").font(.caption.bold())
                }
                .font(.subheadline.weight(.medium)).foregroundStyle(Color.lilac)
                .frame(minWidth: 44, minHeight: 44)
            } else {
                Image(systemName: "line.3.horizontal.decrease").frame(width: 44, height: 44)
            }
        }
        .accessibilityLabel("Filter tasks").accessibilityValue(filter.map(name) ?? "All machines")
        .accessibilityIdentifier("filterWork")
    }

    var body: some View {
        let machines = filter.map { [$0] } ?? fleet.machines
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                Text("Activity").font(.title.bold()).foregroundStyle(Color.porcelain).accessibilityAddTraits(.isHeader)
                    .layoutPriority(1)
                Spacer(minLength: 8)
                if fleet.machines.count > 1 { filters }
                if machines.contains(where: { $0.connected && $0.activityAccess == true }) {
                    Button {
                        query.searching.toggle()
                        if !query.searching { query.search = "" }
                    } label: {
                        Image(systemName: "magnifyingglass").frame(width: 44, height: 44)
                    }
                    .accessibilityLabel("Search tasks").accessibilityIdentifier("searchWork")
                    if fleet.machines.count == 1 { filters }
                }
                tools()
            }
            .buttonStyle(.plain).font(.title3).foregroundStyle(.secondary)
            .padding(.leading, 19).padding(.trailing, 12).frame(minHeight: compact ? 51 : 67)
            if query.searching {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Search activity", text: $query.search)
                        .autocorrectionDisabled().textInputAutocapitalization(.never).submitLabel(.search)
                        .focused($searching).onAppear { searching = true }.accessibilityIdentifier("activitySearch")
                    Button { query.searching = false; query.search = "" } label: {
                        Image(systemName: "xmark.circle.fill").frame(width: 44, height: 44)
                    }.accessibilityLabel("Close search").buttonStyle(.plain)
                }
                .padding(.leading, 12).background(Color.workSurface, in: .rect(cornerRadius: 12))
                .padding(.horizontal, 19)
            }
            if query.kind != .all {
                Button(query.kind.rawValue, systemImage: "xmark") { query.kind = .all }
                    .font(.subheadline.weight(.medium)).foregroundStyle(Color.lilac)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).padding(.horizontal, 20)
                    .accessibilityHint("Show all activity")
            }
            ScrollView {
                VStack(alignment: .leading, spacing: compact ? 7 : 14) {
                    sharedWork(machines)
                }
                .frame(maxWidth: 570, alignment: .leading)
                .padding(.horizontal, 8).padding(.bottom, compact ? 2 : 10)
            }
            .scrollDismissesKeyboard(.immediately)
            .scrollBounceBehavior(.basedOnSize)
            .scrollPosition(id: $listPosition)
            .accessibilityIdentifier("activityList")
        }
        .disabled(locked).privacySensitive()
        .alert("Clear these results from Activity?", isPresented: Binding(
            get: { clearing != nil }, set: { if !$0 { clearing = nil } }
        ), presenting: clearing) { displayed in
            Button("Clear results", role: .destructive) {
                let remote = displayed.remote
                guard !locked, fleet.machines.contains(where: { $0 === remote }), remote.canCleanUp,
                      let feed = remote.feed, feed.machine == displayed.machine else { return }
                remote.clearResults(displayed.items, on: displayed.machine, pairingID: remote.pairingID)
                if remote.sendingWork, let selected, displayed.items.contains(where: { feed.ref($0) == selected }) {
                    self.selected = nil
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: { displayed in
            Text("This won’t delete History on \(name(displayed.remote)).")
        }
        .onChange(of: fleet.machines.map(\.pairingID)) { _, _ in
            if filter == nil { query.pairingID = nil }
            clearing = nil
        }
    }

    @ViewBuilder private func sharedWork(_ machines: [Remote]) -> some View {
        let rows = groupedRows(machines)
        if rows.isEmpty, machines.contains(where: { $0.connected && $0.activityAccess == true && $0.feed != nil }) {
            if query.kind != .all || !query.search.isEmpty {
                emptyState("No matching tasks", message: "Try a different search or filter.")
            } else {
                emptyState("Nothing active", message: "Idle sessions are in Machines.")
            }
        }
        ForEach(WorkItem.Group.allCases, id: \.self) { group in
            if let items = rows[group] { section(group, items: items) }
        }
        ForEach(machines, id: \.pairingID) { remote in
            if !remote.connected || remote.activityAccess != true || remote.feed == nil || remote.feed?.unavailable.isEmpty == false {
                VStack(spacing: 6) {
                    if machines.count > 1 { Text(name(remote)).font(.headline) }
                    status(remote)
                }
                .frame(maxWidth: .infinity).padding(.horizontal, 12)
            }
        }
    }

    private func groupedRows(_ machines: [Remote]) -> [WorkItem.Group: [Row]] {
        var rows: [WorkItem.Group: [Row]] = [:]
        for remote in machines where remote.connected && remote.activityAccess == true {
            guard let feed = remote.feed else { continue }
            for item in feed.items where item.group != .idle && query.matches(item) {
                rows[item.group, default: []].append(Row(item, feed: feed, remote: remote))
            }
        }
        for group in WorkItem.Group.allCases {
            rows[group]?.sort { $0.item.updated_ms > $1.item.updated_ms }
        }
        return rows
    }

    @ViewBuilder private func status(_ remote: Remote) -> some View {
        if !remote.connected {
            Button("Reconnect", systemImage: "arrow.clockwise") { remote.reconnect() }
                .buttonStyle(HeaderButtonStyle()).accessibilityIdentifier("reconnect")
            if let last = remote.lastContact {
                Text("Last contact: \(Text(last, style: .relative)) ago").font(.footnote).foregroundStyle(.secondary)
            }
            Text(remote.notice ?? "Reconnect to see the latest work.")
                .foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
        } else if remote.activityAccess != true {
            emptyState("View Activity is off", message: remote.activityAccess == nil ? "Update Haste on your Mac to share Activity." : "On your Mac, open Haste → Settings → Devices → Advanced access and allow View Activity.")
        } else if let feed = remote.feed {
            if !feed.unavailable.isEmpty {
                Label("Unavailable: \(feed.unavailable.joined(separator: ", "))", systemImage: "exclamationmark.circle")
                    .font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 12)
            }
        } else if let error = remote.feedError {
            Notice(message: error)
        } else {
            ProgressView("Checking Activity…").frame(maxWidth: .infinity)
        }
    }

    private func requestClear(_ items: [Row], from remote: Remote) {
        guard !locked, remote.canCleanUp, let first = items.first(where: { $0.remote === remote }) else { return }
        clearing = Clearing(remote: remote, items: items.compactMap { $0.remote === remote ? $0.item : nil },
                            machine: first.ref.machine)
    }

    @ViewBuilder private func clearResults(_ items: [Row]) -> some View {
        let eligible = fleet.machines.filter { remote in
            remote.direct && remote.feed?.cleanup == true && items.contains { $0.remote === remote }
        }
        if let only = eligible.first {
            Group {
                if eligible.count == 1 {
                    Button { requestClear(items, from: only) } label: {
                        Text("Clear results").frame(minHeight: 44).contentShape(.rect)
                    }.disabled(!only.canCleanUp)
                } else {
                    Menu {
                        ForEach(eligible, id: \.pairingID) { remote in
                            Button(name(remote)) { requestClear(items, from: remote) }.disabled(!remote.canCleanUp)
                        }
                    } label: {
                        Text("Clear results").frame(minHeight: 44).contentShape(.rect)
                    }
                }
            }
            .font(.subheadline).foregroundStyle(.secondary).buttonStyle(.plain)
            .accessibilityIdentifier("clearResults")
            .accessibilityHint("Dismiss only the results shown here for one Mac")
        }
    }

    private func title(_ group: WorkItem.Group, items: [Row]) -> String {
        switch group {
        case .working: return "In progress"
        case .finished:
            let calendar = Calendar.current
            if let newest = items.first, let oldest = items.last,
               calendar.isDateInToday(Date(timeIntervalSince1970: Double(newest.item.updated_ms) / 1000)),
               calendar.isDateInToday(Date(timeIntervalSince1970: Double(oldest.item.updated_ms) / 1000)) {
                return "Finished today"
            }
            return "Finished"
        default: return group.rawValue
        }
    }

    private func section(_ group: WorkItem.Group, items: [Row]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 8) {
                    Text(title(group, items: items))
                        .font(.callout.weight(.semibold))
                    Text(items.count, format: .number).font(.caption.monospacedDigit().bold())
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(Color.porcelain.opacity(0.075), in: .capsule)
                }
                .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                .foregroundStyle(group == .needsYou ? Color.lilac : .secondary)
                Spacer(minLength: 0)
                if group == .finished { clearResults(items) }
            }
            .padding(.horizontal, 11).frame(minHeight: compact ? 32 : 44)
            LazyVStack(spacing: 0) {
                ForEach(items) { row in
                    let remote = row.remote
                    let ref = row.ref
                    let current = selected?.pairingID == ref.pairingID && selected?.machine == ref.machine && selected?.id == ref.id
                    Button {
                        guard !locked, selected != ref, remote.feed?.item(ref)?.revision == ref.revision else { return }
                        searching = false
                        withAnimation(reduced ? nil : .smooth(duration: 0.24)) { selected = ref }
                    } label: {
                        ActivityRow(item: row.item, machine: name(remote), compact: compact, selected: current)
                            .environmentObject(remote)
                            .overlay(alignment: .bottom) {
                                if !current, row.id != items.last?.id { Divider().padding(.leading, 60).padding(.trailing, 12) }
                            }
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(current ? .isSelected : [])
                    .accessibilityIdentifier("work-\(ref.id)")
                }
            }.scrollTargetLayout()
        }
    }
}

private func emptyState(_ title: String, message: String) -> some View {
    VStack(spacing: 8) {
        Text(title).font(.headline)
        Text(message).font(.subheadline).foregroundStyle(.secondary)
    }.multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 20)
}

struct ActivityReview<Tools: View>: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    let ref: WorkRef
    let locked: Bool
    let machines: Bool
    let openActivity: (() -> Void)?
    let compact: Bool
    @Binding var selected: WorkRef?
    @Binding var followUp: WorkDraft?
    let history: () -> Void
    let newTask: () -> Void
    let runCommand: (String) -> Void
    @ViewBuilder let tools: () -> Tools
    @State private var stopping: WorkRef?

    private func back() {
        withAnimation(reduced ? nil : .smooth(duration: 0.24)) { selected = nil }
    }

    private func dismiss() {
        guard !locked, remote.respond(ref, action: .dismiss, text: "dismiss") else { return }
        back()
    }

    var body: some View {
        let item = remote.feed?.item(ref)
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                Button(action: back) {
                    HStack(spacing: 8) {
                        Image(systemName: openActivity == nil ? "chevron.left" : "xmark").font(.subheadline.weight(.semibold))
                        Text(openActivity == nil ? (machines ? "Machines" : "Activity") : "Close")
                        if let item {
                            Image(systemName: "chevron.right").font(.footnote)
                            Text(item.origin).foregroundStyle(Color.porcelain.opacity(0.85))
                        }
                    }
                    .font(.callout.weight(.medium)).foregroundStyle(Color.lilac).lineLimit(1)
                    .frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityIdentifier("backToActivity").disabled(locked)
                Spacer(minLength: 0)
                if let openActivity {
                    Button("View in Activity", action: openActivity)
                        .font(.subheadline.weight(.medium)).foregroundStyle(Color.lilac)
                        .disabled(locked).accessibilityIdentifier("viewInActivity")
                }
                Menu {
                    if let item, item.revision == ref.revision {
                        if remote.canCleanUp {
                            Button("Dismiss", systemImage: "archivebox", action: dismiss)
                        }
                        if item.operation == .stop && remote.canRespond(ref) {
                            Button("Stop task", systemImage: "stop.fill", role: .destructive) { stopping = ref }
                        }
                    }
                    Button("New task", systemImage: "plus", action: newTask)
                    Button("View History", systemImage: "clock.arrow.circlepath", action: history)
                } label: {
                    Image(systemName: "ellipsis").font(.title3.bold()).foregroundStyle(.secondary).frame(width: 44, height: 44)
                }.accessibilityLabel("Task actions").disabled(locked)
                tools()
            }
            .padding(.leading, 21).padding(.trailing, 12).frame(minHeight: 48)
            ScrollView {
                if let item {
                    WorkDetail(item: item, machine: remote.computer ?? "Mac", ref: ref, locked: locked,
                               compact: compact, select: { selected = $0 },
                               surface: .review(start: { followUp = WorkDraft(ref: ref) }, dismiss: dismiss),
                               stop: { stopping = ref }, newTask: newTask, runCommand: runCommand)
                        .frame(maxWidth: 610)
                        .padding(.horizontal, 21).padding(.vertical, compact ? 8 : 17)
                } else {
                    emptyState("Work unavailable", message: remote.connected ? "This item is no longer shared. Check the original session on your Mac." : "Reconnect to check the original session.")
                        .padding()
                }
            }
            .id(MachineTask.ID(pairing: remote.pairingID, task: ref.id))
            .defaultScrollAnchor(item?.simpleResult == true ? .center : .top, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
            .accessibilityIdentifier("workDetail")
        }
        .accessibilityAction(.escape) { if !locked { back() } }
        .modifier(StopConfirmation(ref: ref, locked: locked, stopping: $stopping))
        .privacySensitive()
    }
}

struct StopConfirmation: ViewModifier {
    @EnvironmentObject private var remote: Remote
    let ref: WorkRef?
    let locked: Bool
    @Binding var stopping: WorkRef?

    func body(content: Content) -> some View {
        let item = ref.flatMap { remote.feed?.item($0) }
        content
        .onChange(of: ref) { _, _ in stopping = nil }
        .onChange(of: item?.revision) { _, _ in stopping = nil }
        .alert("Stop this task?", isPresented: Binding(
            get: { stopping != nil }, set: { if !$0 { stopping = nil } }
        ), presenting: stopping) { target in
            Button(item?.source == "Haste" ? "Stop task" : "Stop turn", role: .destructive) {
                guard !locked, target == ref, remote.canRespond(target) else { return }
                remote.respond(target, action: .stop, text: "stop")
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("\(item?.title ?? "This task") on \(remote.computer ?? "Mac") will stop. Changes already made will stay.")
        }
    }
}

struct WorkTime: View {
    let item: WorkItem

    var body: some View {
        if item.updated_ms != 0 {
            let date = Date(timeIntervalSince1970: Double(item.updated_ms) / 1000)
            TimelineView(.everyMinute) { context in
                let minutes = max(0, Int(context.date.timeIntervalSince(date)) / 60)
                Text(minutes == 0 ? "Now" : minutes < 60 ? "\(minutes)m" : minutes < 1440 ? "\(minutes / 60)h" : "\(minutes / 1440)d")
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
        case "waiting": ("questionmark.bubble", .lilac)
        case "working": ("circle.inset.filled", .workRunning)
        case "finished": ("checkmark.circle", .workFinished)
        case "failed": ("exclamationmark.circle.fill", .workFailed)
        case "cancelled": ("stop.circle", .porcelain.opacity(0.7))
        case "idle": ("pause.circle", .porcelain.opacity(0.7))
        default: ("exclamationmark.circle", .porcelain.opacity(0.7))
        }
    }
    var body: some View {
        Label(state == "working" ? "Running" : state.capitalized, systemImage: appearance.0)
            .font(.footnote.weight(.medium)).foregroundStyle(appearance.1)
    }
}

extension WorkItem {
    var identity: String {
        if source == "OMP" { return "OMP · Terminal" }
        return harness == source || harness.isEmpty ? source : "\(harness) · \(source)"
    }
}
