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
}

enum Destination: String, CaseIterable, Identifiable {
    case home, activity, machines, history, discover

    var id: Self { self }
    var title: String { rawValue.capitalized }
    var symbol: String {
        switch self {
        case .home: "house"
        case .activity: "waveform.path.ecg"
        case .machines: "laptopcomputer"
        case .history: "clock.arrow.circlepath"
        case .discover: "sparkles"
        }
    }
}

struct ComputerSidebar: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let destination: Destination
    let navigate: (Destination) -> Void
    let openProfile: () -> Void
    let openSettings: () -> Void
    var close: (() -> Void)?

    var body: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 7) {
                        Wordmark(connected: remote.connected).frame(width: 100, height: 44)
                        if let close {
                            Spacer(minLength: 0)
                            Button("Close navigation", systemImage: "xmark", action: close)
                                .labelStyle(.iconOnly).frame(width: 44, height: 44)
                                .accessibilityIdentifier("closeNavigation")
                        }
                    }
                    .padding(.horizontal, 8).padding(.top, 6).padding(.bottom, 18)
                    ForEach(Destination.allCases) { page in
                        let count = page == .activity ? remote.workGroups[.needsYou]?.count ?? 0 : 0
                        row(page.title, symbol: page.symbol, selected: page == destination, count: count) {
                            navigate(page)
                        }
                        .accessibilityIdentifier(page.rawValue)
                    }
                    Spacer(minLength: 24)
                    Divider().padding(.horizontal, 10).padding(.bottom, 6)
                    row("Profile", symbol: "person.crop.circle", action: openProfile)
                        .accessibilityIdentifier("sidebarProfile")
                    row("Settings", symbol: "gearshape", action: openSettings)
                        .accessibilityIdentifier("voiceSettings")
                }
                .padding(10)
                .frame(maxWidth: .infinity, minHeight: proxy.size.height, alignment: .topLeading)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }

    private func row(_ title: String, symbol: String, selected: Bool = false, count: Int = 0,
                     action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                if !typeSize.isAccessibilitySize {
                    Image(systemName: symbol).frame(width: 20)
                        .foregroundStyle(selected ? Color.lilac : .porcelain.opacity(0.62))
                }
                Text(title)
                    .font(.body.weight(selected ? .semibold : .medium))
                    .multilineTextAlignment(.leading)
                    .minimumScaleFactor(0.8)
                Spacer(minLength: 0)
                if count > 0 {
                    Text(count, format: .number)
                        .font(.caption.monospacedDigit().bold())
                        .padding(.horizontal, 6).frame(minWidth: 23, minHeight: 23)
                        .foregroundStyle(Color.obsidian)
                        .background(Color.lilac, in: .capsule)
                }
            }
            .foregroundStyle(Color.porcelain.opacity(selected ? 1 : 0.8))
            .padding(.horizontal, 10).padding(.vertical, 8)
            .frame(minHeight: 48)
            .background(Color.mercury.opacity(selected ? 0.17 : 0), in: .rect(cornerRadius: 14))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityValue(count > 0 ? "Needs you: \(count)" : "")
        .accessibilityAddTraits(selected ? .isSelected : [])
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
