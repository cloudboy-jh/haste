import SwiftUI

// Page by task, never by array offset or revision. A progress tick can reorder
// the feed without moving the reader or changing the dispatch destination.
struct MachineTask: Identifiable {
    struct ID: Hashable {
        let pairing: UUID
        let task: String
    }
    let id: ID
    let remote: Remote
    let item: WorkItem
    let ref: WorkRef

    @MainActor init(_ item: WorkItem, feed: WorkFeed, remote: Remote) {
        self.id = ID(pairing: remote.pairingID, task: item.id)
        self.remote = remote
        self.item = item
        self.ref = feed.ref(item)
    }
}

struct HomeShelf: View {
    @EnvironmentObject private var fleet: MachineFleet
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var page: MachineTask.ID?
    @State private var recent: WorkRef?
    let width: CGFloat
    let compact: Bool
    let open: (WorkRef) -> Void
    let activity: () -> Void
    let compose: (String) -> Void

    private var tasks: [MachineTask] {
        var result: [MachineTask] = []
        for machine in fleet.machines where machine.connected && machine.activityAccess == true {
            guard let feed = machine.feed else { continue }
            for group in [WorkItem.Group.needsYou, .working] {
                for item in machine.workGroups[group] ?? [] {
                    result.append(MachineTask(item, feed: feed, remote: machine))
                }
            }
            if let recent, let item = feed.item(recent), item.revision == recent.revision, item.group == .finished {
                result.append(MachineTask(item, feed: feed, remote: machine))
            }
        }
        result.sort { lhs, rhs in
            if lhs.item.group != rhs.item.group {
                return lhs.item.group == .needsYou || rhs.item.group == .finished
            }
            return lhs.item.updated_ms > rhs.item.updated_ms
        }
        return result
    }

    var body: some View {
        let items = tasks
        let active = items.prefix { $0.item.group != .finished }.map(\.id)
        let decisions = items.prefix { $0.item.group == .needsYou }.map(\.ref)
        Group {
            if !items.isEmpty {
                carousel(items)
                    .transition(reduced ? .opacity : .asymmetric(insertion: .scale(scale: 0.86, anchor: .top).combined(with: .offset(y: -34)).combined(with: .opacity), removal: .opacity))
            } else if remote.connected && !remote.commandBusy {
                SuggestedTasks(compose: compose).id(remote.pairingID).transition(.opacity)
            }
        }
        .frame(width: width)
        .animation(reduced ? nil : .smooth(duration: 0.32), value: items.isEmpty)
        .onChange(of: active) { previous, now in
            let remaining = Set(now)
            for id in previous where !remaining.contains(id) {
                guard let feed = fleet.machines.first(where: { $0.pairingID == id.pairing })?.feed,
                      let item = feed.items.first(where: { $0.id == id.task }), item.group == .finished else { continue }
                recent = feed.ref(item)
                break
            }
        }
        .task(id: recent) {
            guard recent != nil else { return }
            do { try await Task.sleep(for: .seconds(7)) } catch { return }
            recent = nil
        }
        .onChange(of: decisions) { old, next in
            if let new = next.first(where: { !old.contains($0) }) { page = items.first { $0.ref == new }?.id }
        }
        .onChange(of: items.map(\.id), initial: true) { _, ids in
            if !ids.contains(where: { $0 == page }) { page = ids.first }
        }
    }

    private func carousel(_ items: [MachineTask]) -> some View {
        let index = items.firstIndex { $0.id == page } ?? 0
        let current = items[index]
        let group = current.item.group
        let multiple = items.count > 1
        return VStack(spacing: 0) {
            HStack(spacing: 7) {
                Text(group == .needsYou ? "Needs you" : group == .finished ? "Just finished" : "In progress")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(group == .needsYou ? Color.lilac : .porcelain)
                if group != .finished {
                    Text(items.count { $0.item.group == group }, format: .number)
                        .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                }
                Spacer(minLength: 4)
                Button(action: activity) {
                    HStack(spacing: 5) {
                        Text("Activity").font(.subheadline.weight(.medium))
                        Image(systemName: "chevron.right").font(.caption.bold())
                    }.frame(minHeight: 44).contentShape(.rect)
                }.foregroundStyle(Color.lilac).accessibilityIdentifier("shelfActivity")
            }
            .padding(.horizontal, 2)
            ScrollView(.horizontal) {
                HStack(spacing: 12) {
                    ForEach(items) { task in
                        Button { open(task.ref) } label: {
                            taskCard(task).frame(width: width)
                        }
                        .environmentObject(task.remote)
                        .accessibilityHint("Open task on Home")
                        .accessibilityIdentifier("homeWork-\(task.item.id)")
                        .id(task.id)
                    }
                }.scrollTargetLayout()
            }
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .scrollTargetBehavior(.viewAligned(limitBehavior: .alwaysByOne))
            .scrollPosition(id: $page, anchor: .leading)
            .accessibilityIdentifier("homeCarousel")
            if multiple {
                HStack(spacing: 8) {
                    arrow(-1, from: index, items: items)
                    if items.count <= 7 {
                        HStack(spacing: 6) {
                            ForEach(items.indices, id: \.self) { i in
                                Capsule().fill(Color.porcelain.opacity(index == i ? 0.95 : 0.3))
                                    .frame(width: index == i ? 15 : 6, height: 6)
                            }
                        }.accessibilityHidden(true)
                    } else {
                        Text("\(index + 1) of \(items.count)").font(.caption.monospacedDigit())
                    }
                    arrow(1, from: index, items: items)
                }.foregroundStyle(.secondary)
            }
        }
        .buttonStyle(.plain).privacySensitive()
    }

    private func arrow(_ direction: Int, from index: Int, items: [MachineTask]) -> some View {
        let next = index + direction
        return Button {
            guard items.indices.contains(next) else { return }
            withAnimation(reduced ? nil : .snappy(duration: 0.27)) { page = items[next].id }
        } label: {
            Image(systemName: direction > 0 ? "chevron.right" : "chevron.left")
                .font(.footnote.bold()).frame(width: 44, height: 44).contentShape(.rect)
        }
        .accessibilityLabel(direction > 0 ? "Next task" : "Previous task")
        .accessibilityIdentifier(direction > 0 ? "nextHomeTask" : "previousHomeTask")
        .disabled(!items.indices.contains(next))
    }

    private func taskCard(_ task: MachineTask) -> some View {
        let item = task.item
        let large = typeSize.isAccessibilitySize
        let layout = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 7))
        return VStack(alignment: .leading, spacing: compact ? 10 : 16) {
            layout {
                HStack(spacing: 7) {
                    SessionIcon(item: item, size: 25)
                    Text(item.isApp ? item.origin : item.harness).fontWeight(.medium)
                    if !item.isApp, let project = item.project { Text("· \(project)").foregroundStyle(.secondary).layoutPriority(-1) }
                }
                if !large { Spacer(minLength: 0) }
                Label(fleet.displayName(task.remote), systemImage: task.remote.hostSymbol)
                    .foregroundStyle(.secondary).truncationMode(.middle)
            }.font(.footnote).lineLimit(large ? nil : 1)
            Text(verbatim: item.title).font(.title3.weight(.semibold)).lineLimit(large ? nil : 2)
                .frame(maxWidth: .infinity, alignment: .leading)
            layout {
                HStack(spacing: 6) {
                    if item.state == "working" && !reduced { ProgressView().controlSize(.small).tint(.lilac) }
                    else { WorkState(state: item.state).labelStyle(.iconOnly) }
                    Text(item.progressTitle).lineLimit(large ? nil : 1).contentTransition(.opacity)
                        .animation(reduced ? nil : .smooth(duration: 0.22), value: item.progressTitle)
                }
                if !large { Spacer(minLength: 0) }
                if let changes = item.evidence?.changes {
                    ChangeCounts(changes: changes, showFiles: false).fixedSize()
                }
                if !large { Image(systemName: "chevron.right").font(.caption.bold()) }
            }.font(.subheadline).foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.leading).padding(compact ? 14 : 18)
        .frame(maxWidth: .infinity, minHeight: compact ? 120 : 148, alignment: .leading)
        .background(Color.workSurface, in: .rect(cornerRadius: 20))
        .overlay { RoundedRectangle(cornerRadius: 20).strokeBorder(Color.porcelain.opacity(0.08)) }
        .contentShape(.rect(cornerRadius: 20))
    }
}

private struct SuggestedTasks: View {
    @EnvironmentObject private var remote: Remote
    let compose: (String) -> Void

    var body: some View {
        let actions = TaskUsage(pairing: remote.pairingID).ranked(expanded: remote.expanded, brave: remote.canOpenBraveTab,
                                                                 pc: remote.isPC ? remote.pcControls : nil)
        VStack(alignment: .leading, spacing: 0) {
            if actions.isEmpty {
                Text(PCControls.help)
                    .font(.subheadline).foregroundStyle(.secondary)
            } else {
                Text("Suggested").font(.subheadline.weight(.semibold)).foregroundStyle(.secondary).padding(.bottom, 10)
            }
            ForEach(actions.prefix(3), id: \.self) { action in
                if action != actions.first { Divider() }
                Button { compose(action.command) } label: {
                    HStack(spacing: 12) {
                        Image(systemName: action.symbol).foregroundStyle(.secondary).frame(width: 22)
                        Text(action.title).multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                        Image(systemName: "arrow.up.right").foregroundStyle(.secondary)
                    }.frame(minHeight: 52).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityHint("Edit before sending")
                .accessibilityIdentifier("suggest-\(action.rawValue)")
            }
        }.font(.callout).padding(.horizontal, 5)
    }
}
