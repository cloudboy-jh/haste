import SwiftUI

extension MacSnapshot.App {
    var groupID: String { name.folding(options: .caseInsensitive, locale: nil) }
}

struct AppGroup: Identifiable {
    let id: String
    var app: MacSnapshot.App
    var instances = 1
    var windows: [MacSnapshot.Window] = []

    var count: String { windows.count == 1 ? "1 window" : "\(windows.count) windows" }
}

extension MacSnapshot {
    var appCount: Int { Set(apps.lazy.map(\.groupID)).count }

    // Preserve the Mac's order. A window belongs to its process, even when
    // several processes share a tile and cannot be addressed by name.
    var appGroups: [AppGroup] {
        var groups: [AppGroup] = []
        var names: [String: Int] = [:]
        var owners: [Int: Int] = [:]
        for app in apps {
            let key = app.groupID
            if let index = names[key] {
                groups[index].instances += 1
                if app.frontmost { groups[index].app = app }
                owners[app.pid] = index
            } else {
                names[key] = groups.count
                owners[app.pid] = groups.count
                groups.append(AppGroup(id: key, app: app))
            }
        }
        for window in windows {
            if let index = owners[window.pid] {
                groups[index].windows.append(window)
            }
        }
        return groups
    }
}

struct AppTile: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let group: AppGroup
    let inline: Bool
    let expanded: Bool
    let toggle: () -> Void

    var body: some View {
        let app = group.app
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
            : AnyLayout(HStackLayout(spacing: inline ? 7 : 11))
        Button(action: toggle) {
            layout {
                AppIcon(app: app, size: inline ? 34 : 44).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(app.name).font(inline ? .footnote.weight(.semibold) : .headline)
                    if app.frontmost {
                        Text("In front").font(.caption.weight(.semibold)).foregroundStyle(Color.mercury)
                    }
                    Text(group.windows.count == 1 && group.windows[0].minimized ? "Minimized" : group.count)
                        .font(inline ? .caption : .subheadline).foregroundStyle(.secondary)
                }
                .fixedSize(horizontal: false, vertical: true)
                if !inline && !typeSize.isAccessibilitySize {
                    Spacer(minLength: 0)
                    Image(systemName: expanded ? "chevron.up" : "chevron.down")
                        .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                }
            }
            .padding(inline ? 8 : 12)
            .frame(maxWidth: .infinity, minHeight: 52, maxHeight: .infinity, alignment: .leading)
            .inventoryTile(highlight: expanded)
            .contentShape(.rect(cornerRadius: 18))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(app.name)
        .accessibilityValue("\(app.frontmost ? "In front, " : "")\(group.count), \(expanded ? "Expanded" : "Collapsed")")
        .accessibilityHint(expanded ? "Hide controls" : "Show windows and controls")
        .accessibilityIdentifier("app-\(app.pid)")
    }
}

func commandButton(_ title: String, symbol: String, command: String,
                   run: @escaping (String) -> Void) -> some View {
    Button { run(command) } label: {
        Label(title, systemImage: symbol)
    }
    .accessibilityLabel(command)
    .accessibilityHint("Run on your Mac")
    .accessibilityIdentifier("run-\(command)")
}

struct LayoutCommands: View {
    let app: String
    let runCommand: (String) -> Void

    var body: some View {
        Group {
            commandButton("Left", symbol: "rectangle.lefthalf.filled", command: "Split \(app) left", run: runCommand)
            commandButton("Right", symbol: "rectangle.righthalf.filled", command: "Split \(app) right", run: runCommand)
            commandButton("Center", symbol: "rectangle.center.inset.filled", command: "Center \(app)", run: runCommand)
            commandButton("Maximize", symbol: "arrow.up.left.and.arrow.down.right", command: "Maximize \(app)", run: runCommand)
            commandButton("Restore", symbol: "arrow.uturn.backward", command: "Restore \(app)", run: runCommand)
        }
    }
}

struct AppDetails: View {
    @EnvironmentObject private var remote: Remote
    let group: AppGroup
    let truncated: Bool
    let runCommand: (String) -> Void

    private var app: MacSnapshot.App { group.app }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if group.instances == 1 {
                switch group.id {
                case "brave", "brave browser":
                    if remote.canOpenBraveTab {
                        commandButton("New tab", symbol: "plus.rectangle", command: braveCommand, run: runCommand)
                            .buttonStyle(.glass).controlSize(.large)
                    }
                case "spotify", "music", "apple music":
                    MediaCard(player: group.id == "spotify" ? "Spotify" : "Apple Music", runCommand: runCommand)
                default:
                    EmptyView()
                }
            }
            ForEach(group.windows) { window in
                Label("\(window.label) · \(window.location)", systemImage: "macwindow")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
            if group.instances > 1 {
                Text("\(group.instances) running copies share this name. Window controls are unavailable.")
            } else {
                AppActions(group: group, truncated: truncated, runCommand: runCommand)
                if group.windows.isEmpty {
                    Text(truncated ? "No shared windows." : "No visible windows.")
                } else if group.windows.count > 1 && !truncated {
                    Text("To arrange or minimize \(app.name), leave one window open.")
                }
            }
        }
        .font(.footnote)
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .inventoryTile()
        .disabled(remote.busy)
    }
}

struct AppActions: View {
    @EnvironmentObject private var remote: Remote
    @ScaledMetric(relativeTo: .caption) private var controlWidth: CGFloat = 84
    let group: AppGroup
    let truncated: Bool
    let runCommand: (String) -> Void

    var body: some View {
        let name = group.app.name
        let singleWindow = !truncated && group.windows.count == 1
        if remote.apps || singleWindow {
            GlassEffectContainer(spacing: 4) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: controlWidth))], spacing: 8) {
                    if remote.apps {
                        commandButton("Show", symbol: "macwindow.on.rectangle", command: "Show \(name)", run: runCommand)
                        if singleWindow && !group.windows[0].minimized {
                            commandButton("Minimize", symbol: "minus.rectangle", command: "Minimize \(name)", run: runCommand)
                        }
                    }
                    if singleWindow {
                        LayoutCommands(app: name, runCommand: runCommand)
                    }
                }
                .labelStyle(VerticalControl()).buttonStyle(.plain)
            }
        }
    }
}

private struct VerticalControl: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        VStack(spacing: 5) {
            configuration.icon.font(.title3)
            configuration.title.font(.caption.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
        }
        .multilineTextAlignment(.center)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, minHeight: 60)
        .contentShape(.rect)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 16))
    }
}

extension MacSnapshot.Window {
    var label: String { "Window \(id)" }

    var location: String {
        let screen = display == 0 ? "Unknown display" : "Display \(display)"
        return minimized ? "\(screen) · Minimized" : screen
    }
}
