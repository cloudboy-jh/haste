import SwiftUI

enum RemoteSection: String, CaseIterable, Identifiable {
    case remote, apps, displays, tasks

    var id: Self { self }
    var title: String { rawValue.capitalized }

    var symbol: String {
        switch self {
        case .remote: "waveform"
        case .apps: "square.grid.2x2"
        case .displays: "display"
        case .tasks: "checklist"
        }
    }

    fileprivate func count(in snapshot: MacSnapshot) -> Int? {
        switch self {
        case .remote: nil
        case .apps: snapshot.appCount
        case .displays: snapshot.displays.count
        case .tasks: snapshot.tasks.count
        }
    }
}

struct ComputerSidebar: View {
    @EnvironmentObject var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    @Binding var section: RemoteSection
    let openProfile: () -> Void

    private var snapshot: MacSnapshot? {
        guard remote.connected, remote.expanded, remote.snapshotError == nil else { return nil }
        return remote.snapshot
    }

    var body: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 7) {
                        Image("Hare").resizable().scaledToFit().frame(width: 50, height: 50)
                            .accessibilityHidden(true)
                        Wordmark(connected: remote.connected).frame(maxWidth: 116)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
                    ForEach(RemoteSection.allCases) { item in
                        let selected = item == section
                        Button {
                            section = item
                        } label: {
                            HStack(spacing: 12) {
                                if !typeSize.isAccessibilitySize {
                                    Image(systemName: item.symbol)
                                        .frame(width: 22).foregroundStyle(selected ? Color.mercury : .secondary)
                                        .accessibilityHidden(true)
                                }
                                Text(item.title)
                                Spacer(minLength: 0)
                                if !typeSize.isAccessibilitySize, let snapshot, !snapshot.truncated,
                                   let count = item.count(in: snapshot) {
                                    Text(count, format: .number)
                                        .font(.footnote.monospacedDigit().weight(.medium))
                                        .foregroundStyle(selected ? Color.porcelain : .secondary)
                                        .frame(minWidth: 24, minHeight: 24)
                                        .background(.white.opacity(0.065), in: .capsule)
                                }
                            }
                            .font(.body.weight(selected ? .semibold : .regular))
                            .padding(.horizontal, 14).padding(.vertical, 12)
                            .frame(minHeight: 48)
                            .background {
                                if selected {
                                    RoundedRectangle(cornerRadius: 17)
                                        .fill(.linearGradient(colors: [.mercury.opacity(0.29), .indigo.opacity(0.12)],
                                                              startPoint: .topLeading, endPoint: .bottomTrailing))
                                        .overlay(RoundedRectangle(cornerRadius: 17).strokeBorder(.white.opacity(0.09)))
                                }
                            }
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("section-\(item.rawValue)")
                    }
                    if let snapshot {
                        Divider().padding(.horizontal, 12).padding(.vertical, 6)
                        if snapshot.tasks.contains(where: { $0.state == "approval" }) {
                            Button { section = .tasks } label: {
                                Label("Needs approval on Mac", systemImage: "hand.raised.fill")
                                    .font(.subheadline.weight(.medium)).foregroundStyle(.orange)
                                    .multilineTextAlignment(.leading)
                                    .padding(.horizontal, 12).frame(minHeight: 44).contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint("Show task status")
                            .accessibilityIdentifier("approvalOnMac")
                        }
                        if let front = snapshot.apps.first(where: \.frontmost) {
                            Button { section = .apps } label: {
                                HStack(spacing: 9) {
                                    AppIcon(app: front, size: 35)
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text("In front").font(.caption).foregroundStyle(.secondary)
                                        Text(front.name).font(.subheadline.weight(.medium)).lineLimit(2)
                                    }
                                }
                                .multilineTextAlignment(.leading)
                                .padding(.horizontal, 12).frame(minHeight: 52).contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .privacySensitive()
                        }
                    }
                    if let snapshot, let display = snapshot.displays.first(where: { $0.active == true })
                        ?? snapshot.displays.first(where: \.primary) {
                        Button { section = .displays } label: {
                            VStack(alignment: .leading, spacing: 6) {
                                Label(display.active == true ? "Active display" : "Main display", systemImage: "display")
                                    .font(.footnote).foregroundStyle(.secondary)
                                Text("\(String(display.width)) × \(String(display.height))")
                                    .font(.subheadline.monospacedDigit().weight(.medium))
                            }
                            .padding(.horizontal, 12).frame(minHeight: 52).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .privacySensitive()
                    }
                    Spacer(minLength: 12)
                    Button(action: openProfile) {
                        HStack(spacing: 10) {
                            Image(systemName: "person.crop.circle.fill")
                                .font(.title2).foregroundStyle(Color.mercury)
                            Text("Profile").font(.body.weight(.medium))
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 14).frame(minHeight: 50)
                        .background(.white.opacity(0.065), in: .rect(cornerRadius: 17))
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sidebarProfile")
                }
                .padding(10)
                .frame(maxWidth: .infinity, minHeight: proxy.size.height, alignment: .topLeading)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .glassEffect(.regular, in: .rect(cornerRadius: 30))
    }
}

struct ComputerPanel: View {
    @EnvironmentObject var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    let wide: Bool
    @Binding var section: RemoteSection
    let runCommand: (String) -> Void
    @State private var refreshCount = 0
    @State private var enteringApp = false

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(section.title).font(wide ? .title.bold() : .title2.bold())
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if section == .apps && remote.connected && remote.apps {
                    Button("By name", systemImage: "plus.app") { enteringApp = true }
                        .buttonStyle(.glass).controlSize(.large)
                        .disabled(remote.busy)
                        .accessibilityIdentifier("appByName")
                        .sheet(isPresented: $enteringApp) {
                            NamedAppControls(runCommand: runCommand)
                                .presentationDetents([.medium, .large])
                        }
                }
                if remote.connected && remote.expanded {
                    Button {
                        remote.refresh()
                        if !reduced { refreshCount += 1 }
                    } label: {
                        Label("Refresh \(section.title)", systemImage: "arrow.clockwise")
                            .labelStyle(.iconOnly).symbolEffect(.rotate, value: refreshCount)
                    }
                    .buttonStyle(.glass).controlSize(.large)
                    .accessibilityIdentifier("refreshSnapshot")
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 8)

            if !remote.connected {
                ContentUnavailableView("Mac disconnected", systemImage: "wifi.slash",
                                       description: Text(remote.notice ?? "Reconnect to see your Mac."))
            } else if !remote.expanded {
                ContentUnavailableView {
                    Label("Remote controls are off", systemImage: "lock")
                } description: {
                    Text("Turn on Remote controls in Mac Settings → iPhone.")
                        .accessibilityIdentifier("remoteControlsHint")
                } actions: {
                    if section == .apps && remote.apps {
                        Text("You can still control an app by name.").font(.subheadline)
                    } else if remote.canOpenBraveTab {
                        commandButton("New Brave tab", symbol: "plus.rectangle", command: braveCommand, run: runCommand)
                            .buttonStyle(.glass).controlSize(.large).disabled(remote.busy)
                    }
                }
            } else if let error = remote.snapshotError {
                ContentUnavailableView("Mac unavailable", systemImage: "exclamationmark.triangle",
                                       description: Text(error))
            } else if let snapshot = remote.snapshot {
                InventoryCard(section: section, snapshot: snapshot, wide: wide, runCommand: runCommand, panel: $section)
            } else {
                ProgressView("Checking Mac…").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

// App control is independent of permission to read the running app list.
private struct NamedAppControls: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dismiss) private var dismiss
    @State private var appName = ""
    let runCommand: (String) -> Void

    var body: some View {
        let name = appName.trimmingCharacters(in: .whitespacesAndNewlines)
        NavigationStack {
            Form {
                TextField("App name", text: $appName)
                    .autocorrectionDisabled()
                    .privacySensitive()
                    .accessibilityIdentifier("appName")
                Section {
                    ForEach(["Open", "Show", "Minimize"], id: \.self) { action in
                        Button(action) {
                            dismiss()
                            runCommand("\(action) \(name)")
                        }
                        .disabled(name.isEmpty || !remote.apps || remote.busy)
                    }
                } footer: {
                    Text("Open and Show bring the app to the front on your Mac.")
                }
            }
            .navigationTitle("Control an app")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            }
        }
    }
}

// Inline results inherit their scrolling and margins from LatestOutcome. The
// panel adds navigation and keeps each section’s scroll target across visits.
struct InventoryCard: View {
    let section: RemoteSection
    let snapshot: MacSnapshot
    let wide: Bool
    let runCommand: (String) -> Void
    var panel: Binding<RemoteSection>? = nil

    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .subheadline) private var tileWidth: CGFloat = 126
    @State private var columns = 1
    @State private var expandedApp: String?
    @State private var topApp: String?
    @State private var displayPosition: String?
    @State private var taskPosition: UInt64?

    private var inline: Bool { panel == nil }

    var body: some View {
        Group {
            switch section {
            case .apps:
                apps
            case .displays:
                page(position: $displayPosition) {
                    InventoryDisplays(snapshot: snapshot, inline: inline, wide: wide, runCommand: runCommand) { key in
                        expandedApp = key
                        topApp = key
                        panel?.wrappedValue = .apps
                    }
                }
            case .tasks:
                page(position: $taskPosition) {
                    if snapshot.tasks.isEmpty {
                        InventoryEmpty(title: snapshot.truncated ? "No tasks shared" : "No active tasks", section: section)
                    } else {
                        let size = GridItem(.adaptive(minimum: tileWidth * (inline ? 1.3 : 1.8)), spacing: 10)
                        LazyVGrid(columns: [size], spacing: 10) {
                            ForEach(snapshot.tasks) { task in
                                TaskRow(task: task, inline: inline)
                            }
                        }
                        .scrollTargetLayout()
                    }
                }
            case .remote:
                EmptyView()
            }
        }
        .foregroundStyle(Color.porcelain)
        .multilineTextAlignment(.leading)
        .privacySensitive()
    }

    @ViewBuilder private func page<ID: Hashable, Content: View>(
        position: Binding<ID?>, @ViewBuilder content: () -> Content
    ) -> some View {
        let page = VStack(alignment: .leading, spacing: 10) {
            if snapshot.truncated {
                Label(section == .tasks ? "Partial list from your Mac." :
                        "Partial list from your Mac. Window controls are unavailable.", systemImage: "info.circle")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        if inline {
            page
        } else {
            ScrollView {
                page.padding(.horizontal, wide ? 24 : 16).padding(.vertical, 12)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollPosition(id: position, anchor: .top)
        }
    }

    private var apps: some View {
        let groups = snapshot.appGroups
        let rowWidth = columns
        let minimum = tileWidth * (inline ? 1 : 1.55)
        let maximum = typeSize.isAccessibilitySize ? 1 : (wide ? 4 : 3)
        // Scroll targets are rows. Resolve an app to its current row after a
        // fold, a text size change, or the Mac reordering the frontmost app.
        let position = Binding<String?> {
            guard let topApp, let index = groups.firstIndex(where: { $0.id == topApp }) else { return nil }
            return groups[index - index % rowWidth].id
        } set: { topApp = $0 }
        return page(position: position) {
            if !inline && !remote.apps {
                Label("Turn on App control in Mac Settings → iPhone.",
                      systemImage: "lock")
                    .font(.footnote).foregroundStyle(.secondary)
                    .accessibilityIdentifier("appControlHint")
            }
            if groups.isEmpty {
                InventoryEmpty(title: "No apps shared", section: section)
            } else {
                let rows = stride(from: 0, to: groups.count, by: rowWidth).map { start in
                    (id: groups[start].id, apps: groups[start..<min(start + rowWidth, groups.count)])
                }
                LazyVStack(spacing: 8) {
                    ForEach(rows, id: \.id) { row in
                        VStack(spacing: 8) {
                            HStack(spacing: 8) {
                                ForEach(row.apps) { group in
                                    AppTile(group: group, inline: inline, expanded: expandedApp == group.id) {
                                        withAnimation(reduced ? nil : .snappy(duration: 0.25)) {
                                            expandedApp = expandedApp == group.id ? nil : group.id
                                            if let expandedApp { topApp = expandedApp }
                                        }
                                    }
                                }
                                ForEach(0..<(rowWidth - row.apps.count), id: \.self) { _ in
                                    Color.clear.frame(maxWidth: .infinity).accessibilityHidden(true)
                                }
                            }
                            if let expandedApp, let group = row.apps.first(where: { $0.id == expandedApp }) {
                                AppDetails(group: group, truncated: snapshot.truncated, runCommand: runCommand)
                                    .transition(reduced ? .identity : .move(edge: .top).combined(with: .opacity))
                            }
                        }
                    }
                }
                .scrollTargetLayout()
                .onGeometryChange(for: Int.self) { geometry in
                    let count = Int((geometry.size.width + 8) / (minimum + 8))
                    return max(1, min(count, maximum))
                } action: { columns = $0 }
            }
        }
    }
}

struct InventoryEmpty: View {
    let title: String
    let section: RemoteSection

    var body: some View {
        Label(title, systemImage: section.symbol)
            .font(.subheadline.weight(.medium)).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, minHeight: 72)
    }
}

private struct TaskRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let task: MacSnapshot.TaskInfo
    let inline: Bool

    private var status: (title: String, symbol: String?, color: Color) {
        switch task.state {
        case "approval": ("Awaiting approval on Mac", "hand.raised.fill", .orange)
        case "paused": ("Paused", "pause.circle", .porcelain.opacity(0.72))
        case "running": ("Running", nil, .mercury)
        default: (task.state, "circle", .porcelain.opacity(0.72))
        }
    }

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
            : AnyLayout(HStackLayout(spacing: inline ? 10 : 14))
        layout {
            Group {
                if let symbol = status.symbol {
                    Image(systemName: symbol).font(.title3).foregroundStyle(status.color)
                } else {
                    MercuryMorph(size: 24)
                }
            }
            .frame(minWidth: 26, minHeight: 26).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: "Task \(task.id)").font(inline ? .subheadline.bold() : .headline)
                Text(status.title).font(inline ? .caption : .subheadline).foregroundStyle(status.color)
                if task.selected {
                    Text("Selected on Mac").font(.caption).foregroundStyle(.secondary)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(inline ? 10 : 14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .inventoryTile(highlight: task.selected)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("task-\(task.id)")
    }
}

extension View {
    func inventoryTile(highlight: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        let accent = highlight ? Color.mercury : .porcelain
        return background(accent.opacity(highlight ? 0.14 : 0.055), in: shape)
            .overlay(shape.strokeBorder(
                .linearGradient(colors: [accent.opacity(highlight ? 0.56 : 0.14), accent.opacity(0.035)],
                                startPoint: .topLeading, endPoint: .bottomTrailing)))
    }
}
