import SwiftUI

// The v1 feed contains positions, not terminal contents. Group only the exact
// labels produced by Compi, and never merge session numbers across daemons.
struct MachineSessions {
    struct Session: Identifiable {
        let id: String
        let number: Int
        var tabs: [Int: [Pane]] = [:]
    }
    struct Pane: Identifiable {
        let number: Int
        let item: WorkItem
        var id: String { item.id }
    }

    private(set) var compi: [Session] = []
    private(set) var standalone: [WorkItem] = []
    private(set) var agents: [WorkItem] = []
    private(set) var hasTerminals = false
    private(set) var hasAgents = false

    init(_ feed: WorkFeed?) {
        guard let feed else { return }
        var indices: [String: Int] = [:]
        for item in feed.items where item.source != "Haste" {
            if item.source == "Compi", item.updated_ms == 0,
               let path = item.title.wholeMatch(of: #/Terminal · Session ([1-9][0-9]*) · Tab ([1-9][0-9]*) · Pane ([1-9][0-9]*)/#),
               let scope = item.id.prefixMatch(of: #/compi:[A-Za-z0-9_-]{16}:/#),
               let session = Int(path.1), let tab = Int(path.2), let pane = Int(path.3) {
                let key = "\(scope.0)\(session)"
                let index = indices[key] ?? compi.count
                if index == compi.count {
                    indices[key] = index
                    compi.append(Session(id: key, number: session))
                }
                compi[index].tabs[tab, default: []].append(Pane(number: pane, item: item))
            } else if item.source == "OMP" || item.harness == "Terminal" ||
                        (item.source == "Compi" && item.updated_ms == 0 && item.title.hasPrefix("Terminal · Session ")) {
                standalone.append(item)
            }
            if item.harness != "Terminal" && !item.harness.isEmpty { agents.append(item) }
        }
        let compiSource = feed.sources.contains("Compi") || feed.unavailable.contains("Compi")
        let ompSource = feed.sources.contains("OMP") || feed.unavailable.contains("OMP")
        hasTerminals = compiSource || ompSource || !compi.isEmpty || !standalone.isEmpty
        hasAgents = compiSource || ompSource || !agents.isEmpty
    }
}

struct CompiIcon: View {
    @EnvironmentObject private var remote: Remote
    let size: CGFloat

    var body: some View {
        if remote.connected, remote.expanded, remote.snapshotError == nil,
           let app = remote.snapshot?.apps.first(where: { $0.name == "Compi" }), remote.icons[app.pid] != nil {
            AppIcon(app: app, size: size)
        } else if remote.isPC {
            Image(systemName: "terminal.fill").font(.title).frame(width: size, height: size).accessibilityHidden(true)
        }
    }
}

struct SessionIcon: View {
    @EnvironmentObject private var remote: Remote
    let item: WorkItem
    let size: CGFloat

    var body: some View {
        if item.source == "Haste", item.project != nil, remote.connected, remote.expanded,
           let app = remote.snapshot?.apps.first(where: {
               $0.name == item.origin || $0.playerName == item.origin || (item.origin == "Brave" && $0.name == "Brave Browser")
           }), remote.icons[app.pid] != nil {
            AppIcon(app: app, size: size)
        } else if item.harness == "Haste" {
            Image("Hare").resizable().scaledToFit().frame(width: size, height: size).accessibilityHidden(true)
        } else if item.harness == "Terminal" {
            if item.source == "Compi" { CompiIcon(size: size) }
        } else {
            HarnessTile(item: item, size: size)
        }
    }
}

struct SessionButton: View {
    let item: WorkItem
    var pane: Int?
    let action: () -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    private var subtitle: String {
        let identity = pane != nil ? (item.harness == "Terminal" ? nil : item.harness) : item.identity
        let workers = item.workers.count
        let count = workers == 0 ? nil : workers == 1 ? "1 worker" : "\(workers) workers"
        return [identity, item.model, item.project == item.source ? nil : item.project, count]
            .compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        Button(action: action) {
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 10))
            layout {
                if pane == nil || item.harness != "Terminal" { SessionIcon(item: item, size: pane == nil ? 36 : 26) }
                VStack(alignment: .leading, spacing: 4) {
                    Text(pane.map { "Pane \($0)" } ?? item.title).font(.subheadline.weight(.semibold))
                    let detail = subtitle
                    if !detail.isEmpty { Text(detail).font(.caption).foregroundStyle(.secondary) }
                }.frame(maxWidth: .infinity, alignment: .leading)
                WorkState(state: item.state)
                if !typeSize.isAccessibilitySize {
                    Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
                }
            }
            .multilineTextAlignment(.leading).padding(.vertical, 8).frame(minHeight: 54)
            .contentShape(.rect).accessibilityElement(children: .combine)
        }
        .buttonStyle(.plain).accessibilityIdentifier("work-\(item.id)")
    }
}

struct SessionList: View {
    let feed: WorkFeed
    let sessions: MachineSessions
    let terminals: Bool
    let select: (WorkRef) -> Void
    @State private var search = ""
    @Binding var expanded: Set<String>

    private func matches(_ item: WorkItem) -> Bool {
        let fields: [String?] = [item.title, item.project, item.model, item.harness, item.source]
        return fields.contains { $0?.localizedCaseInsensitiveContains(search) == true }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                TextField(terminals ? "Search terminals" : "Search agents", text: $search)
                    .textFieldStyle(.roundedBorder).autocorrectionDisabled().submitLabel(.search)
                if !feed.unavailable.isEmpty {
                    Text("Unavailable: \(feed.unavailable.joined(separator: ", "))").font(.footnote).foregroundStyle(.secondary)
                }
                let allRows = terminals ? sessions.standalone : sessions.agents
                let rows = search.isEmpty ? allRows : allRows.filter(matches)
                let allGroups = terminals ? sessions.compi : []
                let groups = search.isEmpty ? allGroups : allGroups.filter { session in
                    session.tabs.values.contains { $0.contains { matches($0.item) } }
                }
                if groups.isEmpty && rows.isEmpty {
                    Text(search.isEmpty ? (terminals ? "No shared terminal sessions" : "No shared agent sessions") : "No matching sessions")
                        .foregroundStyle(.secondary).padding(.vertical, 16)
                }
                ForEach(groups) { session in
                    disclosure(session)
                    Divider()
                }
                ForEach(rows) { item in
                    SessionButton(item: item) { select(feed.ref(item)) }
                    Divider()
                }
            }
            .frame(maxWidth: 680, alignment: .leading).padding(16)
        }
        .scrollDismissesKeyboard(.immediately).scrollBounceBehavior(.basedOnSize)
        .accessibilityIdentifier("machineList")
        .onChange(of: terminals) { _, _ in search = "" }
    }

    private func disclosure(_ session: MachineSessions.Session) -> some View {
        DisclosureGroup(isExpanded: Binding(get: { expanded.contains(session.id) }, set: { open in
            if open { expanded.insert(session.id) } else { expanded.remove(session.id) }
        })) {
            ForEach(session.tabs.keys.sorted(), id: \.self) { tab in
                VStack(alignment: .leading, spacing: 2) {
                    Text("Tab \(tab)").font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                        .accessibilityAddTraits(.isHeader)
                    ForEach((session.tabs[tab] ?? []).sorted { $0.number < $1.number }) { pane in
                        SessionButton(item: pane.item, pane: pane.number) { select(feed.ref(pane.item)) }
                    }
                }
                .padding(.leading, 16)
                .overlay(alignment: .leading) { Rectangle().fill(Color(uiColor: .separator)).frame(width: 1) }
                .padding(.leading, 18).padding(.vertical, 6)
            }
        } label: {
            HStack(spacing: 10) {
                CompiIcon(size: 38)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Session \(session.number)").font(.headline)
                    let tabs = session.tabs.count
                    let panes = session.tabs.values.reduce(0) { $0 + $1.count }
                    Text("Compi · \(tabs) \(tabs == 1 ? "tab" : "tabs") · \(panes) \(panes == 1 ? "pane" : "panes")")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }.frame(minHeight: 58).contentShape(.rect)
        }.tint(Color.lilac)
    }
}
