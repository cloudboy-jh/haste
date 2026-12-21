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
        case .apps: snapshot.apps.count
        case .displays: snapshot.displays.count
        case .tasks: snapshot.tasks.count
        }
    }
}

struct ComputerSidebar: View {
    @EnvironmentObject var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    @Binding var section: RemoteSection

    private var snapshot: MacSnapshot? {
        guard remote.connected, remote.expanded, remote.snapshotError == nil else { return nil }
        return remote.snapshot
    }

    var body: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 10) {
                        Image("Hare").resizable().scaledToFit().frame(width: 38, height: 38)
                            .accessibilityHidden(true)
                        Text("Haste").font(.title2.bold()).tracking(-0.8)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 18)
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
                                        .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                                }
                            }
                            .font(.body.weight(selected ? .semibold : .regular))
                            .padding(.horizontal, 14).padding(.vertical, 12)
                            .frame(minHeight: 48)
                            .background(Color.mercury.opacity(selected ? 0.17 : 0), in: .rect(cornerRadius: 18))
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("section-\(item.rawValue)")
                    }
                    Spacer(minLength: 18)
                    if let snapshot {
                        if snapshot.tasks.contains(where: { $0.state == "approval" }) {
                            Button { section = .tasks } label: {
                                Label("Needs approval on Mac", systemImage: "hand.raised.fill")
                                    .font(.subheadline.weight(.medium)).foregroundStyle(.orange)
                                    .multilineTextAlignment(.leading)
                                    .padding(12).contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint("Show task status")
                            .accessibilityIdentifier("approvalOnMac")
                        }
                        if let front = snapshot.apps.first(where: \.frontmost) {
                            Button { section = .apps } label: {
                                VStack(alignment: .leading, spacing: 6) {
                                    Label("In front", systemImage: "macwindow")
                                        .font(.footnote).foregroundStyle(.secondary)
                                    Text(front.name).font(.subheadline.weight(.medium)).lineLimit(2)
                                }
                                .multilineTextAlignment(.leading)
                                .padding(14).contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .privacySensitive()
                        }
                    }
                    if let snapshot, let display = snapshot.displays.first(where: \.primary) {
                        Button { section = .displays } label: {
                            VStack(alignment: .leading, spacing: 6) {
                                Label("Main display", systemImage: "display")
                                    .font(.footnote).foregroundStyle(.secondary)
                                Text("\(String(display.width)) × \(String(display.height))")
                                    .font(.subheadline.monospacedDigit().weight(.medium))
                            }
                            .padding(14).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .privacySensitive()
                    }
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
    let wide: Bool
    @Binding var section: RemoteSection
    let compose: (String) -> Void
    @State private var expandedApp: Int?
    @State private var topApp: Int?
    @State private var refreshCount = 0

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(section.title).font(wide ? .title.bold() : .title2.bold())
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if remote.connected && remote.expanded {
                    Button {
                        remote.refresh()
                        refreshCount += 1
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
                    Text("To see \(section.title.lowercased()), turn on Remote controls for this iPhone in Haste → Settings → Devices on your Mac.")
                        .accessibilityIdentifier("remoteControlsHint")
                } actions: {
                    reviewButton("New Brave tab", symbol: "plus.rectangle", command: braveCommand, compose: compose)
                        .buttonStyle(.glass).controlSize(.large)
                }
            } else if let error = remote.snapshotError {
                ContentUnavailableView("Mac unavailable", systemImage: "exclamationmark.triangle",
                                       description: Text(error))
            } else if let snapshot = remote.snapshot {
                if snapshot.truncated {
                    Label("Partial list from your Mac. Window controls are unavailable.", systemImage: "info.circle")
                        .font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 16)
                }
                details(snapshot).privacySensitive()
            } else {
                ProgressView("Checking Mac…").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    @ViewBuilder private func details(_ snapshot: MacSnapshot) -> some View {
        switch section {
        case .apps:
            if snapshot.apps.isEmpty {
                ContentUnavailableView("No apps shared", systemImage: section.symbol)
            } else {
                let windows = Dictionary(grouping: snapshot.windows, by: \.pid)
                let names = snapshot.apps.reduce(into: [String: Int]()) {
                    $0[$1.name.lowercased(), default: 0] += 1
                }
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(snapshot.apps) { app in
                            AppRow(app: app, windows: windows[app.pid] ?? [],
                                   unique: names[app.name.lowercased()] == 1,
                                   truncated: snapshot.truncated, expanded: expandedApp == app.id,
                                   toggle: {
                                       expandedApp = expandedApp == app.id ? nil : app.id
                                       if let expandedApp { topApp = expandedApp }
                                   }, compose: compose)
                        }
                    }
                    .scrollTargetLayout()
                    .padding(16)
                }
                .scrollPosition(id: $topApp, anchor: .top)
            }
        case .displays:
            Displays(snapshot: snapshot) { pid in
                expandedApp = pid
                topApp = pid
                section = .apps
            }
        case .tasks:
            if snapshot.tasks.isEmpty {
                ContentUnavailableView(snapshot.truncated ? "No tasks shared" : "No active tasks",
                                       systemImage: section.symbol)
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(snapshot.tasks) { task in
                            TaskRow(task: task)
                        }
                    }
                    .padding(16)
                }
            }
        case .remote:
            EmptyView() // Home owns the microphone and command review.
        }
    }
}

private let braveCommand = "Open one new tab in Brave"

private func reviewButton(_ title: String, symbol: String, command: String,
                          compose: @escaping (String) -> Void) -> some View {
    Button { compose(command) } label: {
        Label(title, systemImage: symbol)
    }
    .accessibilityLabel(command)
    .accessibilityHint("Review before sending")
    .accessibilityIdentifier("review-\(command)")
}

private struct AppRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let app: MacSnapshot.App
    let windows: [MacSnapshot.Window]
    let unique: Bool
    let truncated: Bool
    let expanded: Bool
    let toggle: () -> Void
    let compose: (String) -> Void

    private var summary: String {
        let count = windows.count == 1 ? "1 window" : "\(windows.count) windows"
        let description = app.frontmost ? "In front · \(count)" : count
        return unique ? description : "\(description) · PID \(app.pid)"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Button(action: toggle) {
                HStack(spacing: 12) {
                    if !typeSize.isAccessibilitySize {
                        Text(app.name.prefix(1)).font(.title3.weight(.medium))
                            .frame(width: 40, height: 40)
                            .background(.white.opacity(0.08), in: .rect(cornerRadius: 12))
                    }
                    VStack(alignment: .leading, spacing: 3) {
                        Text(app.name).font(.headline)
                        Text(summary).font(.subheadline).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: expanded ? "chevron.up" : "chevron.down")
                        .font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                }
                .frame(minHeight: 44)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(app.name)
            .accessibilityValue("\(summary), \(expanded ? "Expanded" : "Collapsed")")
            .accessibilityHint(expanded ? "Hide controls" : "Show windows and controls")
            .accessibilityIdentifier("app-\(app.pid)")

            if expanded {
                Divider()
                ForEach(windows) { window in
                    Label("\(window.label) · \(window.location)", systemImage: "macwindow")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                if unique {
                    appControls
                }
                if !unique {
                    Text("Multiple apps share this name.")
                } else if windows.isEmpty {
                    Text("No visible windows.")
                } else if windows.count != 1 || windows[0].minimized {
                    Text("Window controls need one visible window.")
                } else if app.frontmost {
                    Text("Only background windows can be arranged.")
                } else if !truncated {
                    windowControls
                }
            }
        }
        .font(.footnote)
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.white.opacity(expanded ? 0.085 : 0.05), in: .rect(cornerRadius: 22))
    }

    @ViewBuilder private var appControls: some View {
        switch app.name.lowercased() {
        case "brave", "brave browser":
            reviewButton("New tab", symbol: "plus.rectangle", command: braveCommand, compose: compose)
                .buttonStyle(.glass).controlSize(.large)
        case "spotify", "music", "apple music":
            let player = app.name.lowercased() == "spotify" ? "Spotify" : "Apple Music"
            HStack {
                reviewButton("Pause", symbol: "pause.fill", command: "Pause \(player)", compose: compose)
                reviewButton("Resume", symbol: "play.fill", command: "Resume \(player)", compose: compose)
                reviewButton("Next", symbol: "forward.end.fill", command: "Next track in \(player)", compose: compose)
            }
            .labelStyle(.iconOnly).buttonStyle(.glass).controlSize(.large)
        default:
            EmptyView()
        }
    }

    private var windowControls: some View {
        GlassEffectContainer(spacing: 4) {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 156 : 94))], spacing: 8) {
                layout("Left", "rectangle.lefthalf.filled", "Split \(app.name) left")
                layout("Right", "rectangle.righthalf.filled", "Split \(app.name) right")
                layout("Center", "rectangle.center.inset.filled", "Center \(app.name)")
                layout("Maximize", "arrow.up.left.and.arrow.down.right", "Maximize \(app.name)")
                layout("Restore", "arrow.uturn.backward", "Restore \(app.name)")
            }
        }
    }

    private func layout(_ title: String, _ symbol: String, _ command: String) -> some View {
        reviewButton(title, symbol: symbol, command: command, compose: compose)
            .labelStyle(VerticalControl()).buttonStyle(.plain)
    }
}

private struct VerticalControl: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        VStack(spacing: 6) {
            configuration.icon.font(.title3)
            configuration.title.font(.caption.weight(.medium))
        }
        .frame(maxWidth: .infinity, minHeight: 68)
        .contentShape(.rect)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 18))
    }
}

private extension MacSnapshot.Window {
    var label: String { "Window \(id)" }

    var location: String {
        let screen = display == 0 ? "Unknown display" : "Display \(display)"
        return minimized ? "\(screen) · Minimized" : screen
    }
}

private struct Displays: View {
    let snapshot: MacSnapshot
    let openApp: (Int) -> Void

    var body: some View {
        let apps = Dictionary(uniqueKeysWithValues: snapshot.apps.lazy.map { ($0.pid, $0) })
        let windows = Dictionary(grouping: snapshot.windows, by: \.display)
        if snapshot.displays.isEmpty && windows.isEmpty {
            ContentUnavailableView("No displays shared", systemImage: "display")
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 18) {
                    ForEach(snapshot.displays) { display in
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(spacing: 14) {
                                RoundedRectangle(cornerRadius: 5)
                                    .strokeBorder(.secondary, lineWidth: 2)
                                    .aspectRatio(CGFloat(display.width) / CGFloat(display.height), contentMode: .fit)
                                    .frame(width: 58, height: 48)
                                    .overlay(Text(display.id, format: .number).font(.headline))
                                    .accessibilityHidden(true)
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(display.primary ? "Display \(display.id) · Main" : "Display \(display.id)")
                                        .font(.headline)
                                    Text(verbatim: "\(display.width) × \(display.height)")
                                        .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                                }
                            }
                            .accessibilityElement(children: .combine)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("display-\(display.id)")
                            windowList(windows[display.id] ?? [], apps: apps)
                        }
                    }
                    if let unknown = windows[0] {
                        Text("Unknown display").font(.headline).accessibilityAddTraits(.isHeader)
                        windowList(unknown, apps: apps)
                    }
                }
                .padding(16)
            }
        }
    }

    @ViewBuilder private func windowList(_ windows: [MacSnapshot.Window], apps: [Int: MacSnapshot.App]) -> some View {
        if windows.isEmpty {
            Text("No shared windows").font(.subheadline).foregroundStyle(.secondary)
        } else {
            ForEach(windows) { window in
                if let app = apps[window.pid] {
                    Button { openApp(app.pid) } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "macwindow").foregroundStyle(.secondary)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(app.name)
                                Text(window.minimized ? "\(window.label) · Minimized" : window.label)
                                    .font(.footnote).foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right").font(.footnote).foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 44).padding(.vertical, 6).padding(.horizontal, 14)
                        .background(.white.opacity(0.06), in: .rect(cornerRadius: 16))
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint("Show app controls")
                    .accessibilityIdentifier("window-\(window.id)")
                }
            }
        }
    }
}

private struct TaskRow: View {
    let task: MacSnapshot.TaskInfo

    private var status: (title: String, symbol: String, color: Color) {
        switch task.state {
        case "approval": ("Awaiting approval on Mac", "hand.raised.fill", .orange)
        case "paused": ("Paused", "pause.circle.fill", .gray)
        case "running": ("Running", "waveform.path", .mint)
        default: (task.state, "circle", .gray)
        }
    }

    var body: some View {
        HStack(spacing: 14) {
            Image(systemName: status.symbol).font(.title2).foregroundStyle(status.color)
                .frame(width: 28).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: "Task \(task.id)").font(.headline.monospacedDigit())
                Text(status.title).font(.subheadline).foregroundStyle(.secondary)
                if task.selected {
                    Text("Selected on Mac").font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
        .padding(16).frame(maxWidth: .infinity, alignment: .leading)
        .background(.white.opacity(0.06), in: .rect(cornerRadius: 20))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("task-\(task.id)")
    }
}
