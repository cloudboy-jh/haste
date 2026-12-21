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
                    Text(group.count).font(inline ? .caption : .subheadline).foregroundStyle(.secondary)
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

let braveCommand = "Open one new tab in Brave"

func reviewButton(_ title: String, symbol: String, command: String,
                  compose: @escaping (String) -> Void) -> some View {
    Button { compose(command) } label: {
        Label(title, systemImage: symbol)
    }
    .accessibilityLabel(command)
    .accessibilityHint("Review before sending")
    .accessibilityIdentifier("review-\(command)")
}

struct AppDetails: View {
    @ScaledMetric(relativeTo: .caption) private var controlWidth: CGFloat = 86
    let group: AppGroup
    let truncated: Bool
    let compose: (String) -> Void

    private var app: MacSnapshot.App { group.app }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if group.instances == 1 {
                switch group.id {
                case "brave", "brave browser":
                    reviewButton("New tab", symbol: "plus.rectangle", command: braveCommand, compose: compose)
                        .buttonStyle(.glass).controlSize(.large)
                case "spotify", "music", "apple music":
                    MediaCard(player: group.id == "spotify" ? "Spotify" : "Apple Music", compose: compose)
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
            } else if group.windows.isEmpty {
                Text(truncated ? "No shared windows." : "No visible windows.")
            } else if !truncated {
                if group.windows.count != 1 || group.windows[0].minimized {
                    Text("Window controls need one visible window.")
                } else if app.frontmost {
                    Text("Only background windows can be arranged.")
                } else {
                    windowControls
                }
            }
        }
        .font(.footnote)
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.obsidian.opacity(0.48), in: .rect(cornerRadius: 18))
    }

    private var windowControls: some View {
        GlassEffectContainer(spacing: 4) {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: controlWidth))], spacing: 8) {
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
