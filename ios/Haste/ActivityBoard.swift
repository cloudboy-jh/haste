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
            Image(systemName: "line.3.horizontal.decrease")
                .foregroundStyle(filter != nil || query.kind != .all ? Color.lilac : Color.porcelain)
                .frame(width: 44, height: 44)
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
                if machines.contains(where: { $0.connected && $0.activityAccess == true }) {
                    Button {
                        query.searching.toggle()
                        if !query.searching { query.search = "" }
                    } label: {
                        Image(systemName: "magnifyingglass").frame(width: 44, height: 44)
                    }
                    .accessibilityLabel("Search tasks").accessibilityIdentifier("searchWork")
                }
                if fleet.machines.count > 1 || machines.first?.activityAccess == true { filters }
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
            if query.kind != .all || filter != nil {
                Button([filter.map(name), query.kind == .all ? nil : query.kind.rawValue].compactMap { $0 }.joined(separator: " · "),
                       systemImage: "xmark") {
                    query.kind = .all
                    query.pairingID = nil
                }
                .font(.subheadline.weight(.medium)).foregroundStyle(Color.lilac)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).padding(.horizontal, 20)
                .accessibilityHint("Clear filters")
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
            emptyState(remote.activityAccess == nil ? "Activity unavailable" : "View Activity is off", message: remote.activityHelp)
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
            .accessibilityHint("Dismiss only the results shown here for one computer")
        }
    }

    private func section(_ group: WorkItem.Group, items: [Row]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 6) {
                    Text(group.rawValue).font(.subheadline.weight(.semibold))
                    Text(items.count, format: .number).font(.footnote.monospacedDigit())
                }
                .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                .foregroundStyle(group == .needsYou ? Color.lilac : .secondary)
                Spacer(minLength: 0)
                if group == .finished {
                    if compact && selected != nil {
                        if items.contains(where: { $0.remote.canCleanUp }) {
                            Menu { clearResults(items) } label: {
                                Image(systemName: "ellipsis").frame(width: 44, height: 44)
                            }.accessibilityLabel("Result actions")
                        }
                    } else { clearResults(items) }
                }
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
                        ActivityRow(item: row.item, machine: fleet.machines.count > 1 && filter == nil ? name(remote) : nil,
                                    compact: compact, selected: current)
                            .environmentObject(remote)
                            .overlay(alignment: .bottom) {
                                if group != .needsYou, !current, row.id != items.last?.id {
                                    Divider().padding(.leading, 62).padding(.trailing, 12)
                                }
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
    @EnvironmentObject private var fleet: MachineFleet
    @Environment(\.accessibilityReduceMotion) private var reduced
    let ref: WorkRef
    let locked: Bool
    let machines: Bool
    let openActivity: (() -> Void)?
    let compact: Bool
    @Binding var selected: WorkRef?
    let sidebarHidden: Binding<Bool>?
    let history: () -> Void
    let newTask: () -> Void
    let runCommand: (String) -> Void
    @ViewBuilder let tools: () -> Tools
    @State private var stopping: WorkRef?
    @State private var reading = ScrollPosition(edge: .top)
    @State private var bookmark: Page?
    @State private var choice: Int?

    private struct Page: Equatable {
        let width, height, offset, viewport: CGFloat
        let answer: WorkRef?
        init(_ geometry: ScrollGeometry, answer: WorkRef?) {
            self.answer = answer
            width = geometry.containerSize.width
            height = geometry.contentSize.height
            offset = geometry.contentOffset.y + geometry.contentInsets.top
            viewport = geometry.containerSize.height
        }
    }

    private var displayedAnswer: WorkRef? {
        if case .received = remote.answer(for: ref) { return ref }
        return nil
    }

    private func preserveReading(_ old: Page, _ new: Page) {
        // The answer itself must disappear while offline. Keep only the
        // position, and restore it only when this exact answer is visible.
        if old.answer == ref, new.answer == nil {
            if old.height > old.viewport { bookmark = old.offset > 0 ? old : nil }
            return
        }
        guard new.answer == ref else { return }
        if let bookmark, bookmark.answer != ref { self.bookmark = nil }
        let page = bookmark ?? old
        guard page.answer == ref, page.width != new.width || bookmark != nil,
              page.offset > 0, page.height > page.viewport else { return }
        // A wide layout may fit the entire answer. Keep the narrow position
        // until there is somewhere to scroll again.
        guard new.height > new.viewport else {
            if bookmark == nil { bookmark = page }
            return
        }
        bookmark = nil
        if page.offset + page.viewport >= page.height - 1 {
            reading.scrollTo(edge: .bottom)
        } else {
            reading.scrollTo(y: page.offset * new.height / page.height)
        }
    }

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
                if let sidebarHidden {
                    Button {
                        withAnimation(reduced ? nil : .smooth(duration: 0.24)) {
                            sidebarHidden.wrappedValue.toggle()
                        }
                    } label: {
                        Image(systemName: "sidebar.leading").frame(width: 44, height: 44)
                    }
                    .buttonStyle(.plain).foregroundStyle(Color.lilac)
                    .accessibilityLabel(sidebarHidden.wrappedValue ? "Show sidebar" : "Hide sidebar")
                    .accessibilityIdentifier("activitySidebar")
                }
                if sidebarHidden == nil {
                    Button(action: back) {
                        Label(openActivity == nil ? (machines ? "Machines" : "Activity") : "Close",
                              systemImage: openActivity == nil ? "chevron.left" : "xmark")
                            .font(.callout.weight(.medium)).foregroundStyle(Color.lilac).lineLimit(1)
                            .frame(minHeight: 44).contentShape(.rect)
                    }
                    .buttonStyle(.plain).accessibilityIdentifier("backToActivity").disabled(locked)
                }
                Spacer(minLength: 0)
                if let receipt = remote.inlineReceipt(for: ref) {
                    Text(receipt)
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(remote.sendingWork ? Color.secondary : Color.workFinished)
                        .multilineTextAlignment(.trailing)
                        .accessibilityIdentifier("workReceipt")
                }
                if let openActivity {
                    Button("View in Activity", action: openActivity)
                        .font(.subheadline.weight(.medium)).foregroundStyle(Color.lilac)
                        .disabled(locked).accessibilityIdentifier("viewInActivity")
                }
                Menu {
                    if sidebarHidden != nil {
                        Button("Close task", systemImage: "xmark", action: back)
                    }
                    if let item, item.revision == ref.revision {
                        if let model = item.model { Text(model) }
                        #if HASTE_PUSH
                        if remote.supportsWorkLive, item.state == "working" || item.state == "waiting" {
                            WorkLiveControl(ref: ref)
                        }
                        #endif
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
                }.accessibilityLabel("Task actions").accessibilityIdentifier("taskActions").disabled(locked)
                tools()
            }
            .padding(.leading, 21).padding(.trailing, 12).frame(minHeight: 48)
            ScrollView {
                if let item {
                    WorkDetail(item: item, machine: fleet.displayName(remote), ref: ref, locked: locked,
                               compact: compact, select: { selected = $0 },
                               surface: .review(dismiss: dismiss),
                               stop: { stopping = ref }, newTask: newTask, runCommand: runCommand, choice: $choice)
                        .frame(maxWidth: 640)
                        .padding(.horizontal, sidebarHidden == nil ? 21 : 30).padding(.vertical, compact ? 8 : 17)
                } else if !remote.connected {
                    emptyState("Connection lost", message: unavailableMessage)
                    Button("Reconnect", systemImage: "arrow.clockwise", action: remote.reconnect)
                        .buttonStyle(.bordered).controlSize(.large).tint(.lilac).accessibilityIdentifier("reconnectTask")
                } else if remote.feed == nil && remote.activityAccess == true && remote.feedError == nil {
                    ProgressView("Checking Activity…").padding()
                } else {
                    emptyState("Work unavailable", message: remote.feedError ?? unavailableMessage).padding()
                }
            }
            .scrollPosition($reading)
            .onScrollGeometryChange(for: Page.self, of: { Page($0, answer: displayedAnswer) }, action: preserveReading)
            .onChange(of: ref) { old, new in
                bookmark = nil
                if old.id != new.id || old.pairingID != new.pairingID || item?.finishedAgentTurn == true {
                    reading.scrollTo(edge: .top)
                }
            }
            .id(MachineTask.ID(pairing: remote.pairingID, task: ref.id))
            .defaultScrollAnchor(item?.simpleResult == true ? .center : .top, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
            .accessibilityIdentifier("workDetail")
        }
        .frame(maxWidth: .infinity)
        .onChange(of: ref) { _, _ in choice = nil }
        .onChange(of: remote.activityAccess) { _, access in
            if access == false { choice = nil }
        }
        .accessibilityAction(.escape) { if !locked { back() } }
        .modifier(StopConfirmation(ref: ref, locked: locked, stopping: $stopping))
        .privacySensitive()
    }

    private var unavailableMessage: String {
        guard remote.connected else { return "Reconnect to check the original session." }
        guard remote.activityAccess == true else { return remote.activityHelp }
        return "This item is no longer shared. Check the original session on your \(remote.hostKind)."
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
            Text("\(item?.title ?? "This task") on \(remote.hostName) will stop. Changes already made will stay.")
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
