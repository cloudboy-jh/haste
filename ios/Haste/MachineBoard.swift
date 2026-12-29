import SwiftUI

enum MachinePage: Hashable {
    case overview, inventory(RemoteSection), terminals, agents, system

    var title: String {
        switch self {
        case .overview: "Overview"
        case .inventory(let section): section.title
        case .terminals: "Terminals"
        case .agents: "Agents"
        case .system: "System"
        }
    }

    var tab: Self {
        switch self {
        case .inventory(.displays), .inventory(.tasks): .system
        default: self
        }
    }
}

struct MachineBoard<Tools: View>: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    let wide: Bool
    let compact: Bool
    @Binding var page: MachinePage
    @Binding var selected: WorkRef?
    @Binding var expanded: Set<String>
    let openActivity: () -> Void
    let typeRequest: () -> Void
    let runCommand: (String) -> Void
    @ViewBuilder let tools: () -> Tools

    private var name: String { remote.hostName }
    private var feed: WorkFeed? { remote.connected && remote.activityAccess == true ? remote.feed : nil }
    private var tabs: [MachinePage] {
        var pages: [MachinePage] = [.overview]
        if remote.expanded || remote.apps { pages.append(.inventory(.apps)) }
        if feed != nil {
            if remote.sessions.hasTerminals { pages.append(.terminals) }
            if remote.sessions.hasAgents { pages.append(.agents) }
        }
        if remote.expanded { pages.append(.system) }
        return pages
    }

    var body: some View {
        VStack(spacing: 0) {
            if remote.connected {
                header
                let pages = tabs
                if pages.count > 1 { navigation(pages) }
                Group {
                    switch page {
                    case .inventory(let section):
                        ComputerPanel(wide: wide, section: Binding(get: { section }, set: { page = .inventory($0) }), runCommand: runCommand)
                    case .terminals, .agents:
                        if let feed {
                            SessionList(feed: feed, sessions: remote.sessions, terminals: page == .terminals,
                                        select: select, expanded: $expanded)
                        }
                    case .overview, .system:
                        ScrollView {
                            Group {
                                if page == .overview { overview } else { system }
                            }
                            .frame(maxWidth: wide ? 900 : 570, alignment: .leading)
                            .padding(.horizontal, wide ? 24 : 16).padding(.vertical, 10)
                        }
                        .scrollBounceBehavior(.basedOnSize)
                        .accessibilityIdentifier("machineList")
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .onChange(of: pages, initial: true) { _, available in
                    if !available.contains(page.tab) { page = .overview }
                }
            } else {
                offline
            }
        }
        .privacySensitive()
    }

    private var header: some View {
        HStack(spacing: 12) {
            MachineArtwork(kind: remote.isPC ? .pc : .mac).frame(width: compact ? 54 : 78)
            VStack(alignment: .leading, spacing: 4) {
                Text(name).font(compact ? .headline : .title2.bold()).lineLimit(1).truncationMode(.middle)
                    .accessibilityAddTraits(.isHeader).accessibilityIdentifier("computer")
                let status = wide ? AnyLayout(HStackLayout(spacing: 9)) : AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
                status {
                    HStack(spacing: 5) {
                        Circle().fill(Color.workFinished).frame(width: 7, height: 7)
                        if remote.isPC { Text("Windows PC ·") }
                        Text("Connected").accessibilityIdentifier("connection")
                    }
                    if feed != nil, !counts.isEmpty {
                        Text(counts).foregroundStyle(Color.lilac).accessibilityIdentifier("machineCounts")
                    }
                }
                .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            tools()
        }
        .padding(.horizontal, wide ? 24 : 16).padding(.vertical, compact ? 2 : 8)
    }

    private var counts: String {
        let needs = remote.workGroups[.needsYou]?.count ?? 0
        let running = remote.workGroups[.working]?.count ?? 0
        if needs == 0 { return running == 0 ? "" : "\(running) working" }
        let attention = needs == 1 ? "1 needs you" : "\(needs) need you"
        return running == 0 ? attention : "\(attention)  ·  \(running) working"
    }

    private func navigation(_ pages: [MachinePage]) -> some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: wide ? 28 : 10) {
                    ForEach(pages, id: \.self) { tab in
                        let active = page.tab == tab
                        Button { page = tab } label: {
                            Text(tab.title).font(.subheadline.weight(active ? .semibold : .medium))
                                .foregroundStyle(active ? Color.lilac : .porcelain.opacity(0.8))
                                .frame(minWidth: 44, minHeight: 44).contentShape(.rect)
                                .overlay(alignment: .bottom) {
                                    if active { Capsule().fill(Color.mercury).frame(height: 3) }
                                }
                        }
                        .buttonStyle(.plain).id(tab)
                        .accessibilityAddTraits(active ? .isSelected : [])
                        .accessibilityIdentifier("machine-\(tab.title)")
                    }
                }.padding(.horizontal, wide ? 24 : 16)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .onChange(of: page.tab, initial: true) { old, tab in
                withAnimation(reduced || old == tab ? nil : .easeOut(duration: 0.18)) { proxy.scrollTo(tab) }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .overlay(alignment: .bottom) { Divider() }
    }

    private var overview: some View {
        let columns = wide && !typeSize.isAccessibilitySize
            ? AnyLayout(HStackLayout(alignment: .top, spacing: 32))
            : AnyLayout(VStackLayout(alignment: .leading, spacing: 12))
        return columns {
            MachineRemote(compact: false, openMachines: { page = .overview }, openApps: { page = .inventory(.apps) },
                          typeRequest: typeRequest, runCommand: runCommand)
                .frame(maxWidth: .infinity)
            VStack(alignment: .leading, spacing: 10) {
                if let feed {
                    let active = remote.activeWork
                    if !active.isEmpty || remote.isPC {
                        Button(action: openActivity) {
                            HStack {
                                Text("Activity").font(.headline)
                                Spacer()
                                Text("View all").font(.subheadline).foregroundStyle(Color.lilac)
                                Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(Color.lilac)
                            }.frame(minHeight: 44).contentShape(.rect)
                        }.buttonStyle(.plain)
                        ForEach(active) { item in
                            SessionButton(item: item) { select(feed.ref(item)) }
                        }
                        if active.isEmpty {
                            Text("No active tasks").font(.subheadline).foregroundStyle(.secondary)
                        }
                    }
                    if !feed.unavailable.isEmpty {
                        Text("Unavailable: \(feed.unavailable.joined(separator: ", "))").font(.footnote).foregroundStyle(.secondary)
                    }
                } else if let error = remote.feedError {
                    Notice(message: error)
                } else if remote.isPC {
                    if remote.activityAccess == true {
                        ProgressView("Checking Activity…")
                    } else {
                        Notice(message: remote.activityHelp)
                    }
                }
                if remote.expanded, remote.snapshotError == nil, let snapshot = remote.snapshot {
                    ComputerOverview(snapshot: snapshot) { page = .inventory($0) }
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    @ViewBuilder private var system: some View {
        if remote.expanded, let error = remote.snapshotError {
            Button(action: remote.refresh) { Label(error, systemImage: "arrow.clockwise") }
        } else if remote.expanded, let snapshot = remote.snapshot {
            let columns = wide && !typeSize.isAccessibilitySize
                ? AnyLayout(HStackLayout(alignment: .top, spacing: 32))
                : AnyLayout(VStackLayout(spacing: 10))
            columns {
                VStack(spacing: 8) {
                    if let map = DisplayMap(snapshot.displays) {
                        map.frame(height: wide ? 165 : 110)
                    }
                    ComputerOverview(snapshot: snapshot) { page = .inventory($0) }
                }.frame(maxWidth: .infinity)
                if !snapshot.tasks.isEmpty {
                    InventoryCard(section: .tasks, snapshot: snapshot, wide: wide, runCommand: runCommand)
                        .frame(maxWidth: .infinity)
                }
            }
        } else {
            ProgressView("Checking Mac…")
        }
    }

    private func select(_ ref: WorkRef) {
        guard remote.connected, feed?.item(ref)?.revision == ref.revision else { return }
        selected = ref
    }

    private var offline: some View {
        ScrollView {
            VStack(spacing: 14) {
                MachineArtwork(kind: remote.isPC ? .pc : .mac).frame(width: 134).saturation(0)
                Text("\(name) is offline").font(.title2.bold())
                Text(remote.notice ?? "Work may still be running. Reconnect to check progress.").foregroundStyle(.secondary)
                if let last = remote.lastContact { Text("Last contact: \(Text(last, style: .relative)) ago").font(.footnote) }
                Button("Reconnect", action: remote.reconnect).buttonStyle(.glassProminent).tint(.mercury)
                    .controlSize(.large).accessibilityIdentifier("reconnect")
            }
            .multilineTextAlignment(.center).frame(maxWidth: 420).padding(20)
        }.defaultScrollAnchor(.center, for: .alignment).scrollBounceBehavior(.basedOnSize)
    }
}
