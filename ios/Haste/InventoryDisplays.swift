import SwiftUI

struct InventoryDisplays: View {
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var selectedWindow: Int?
    let snapshot: MacSnapshot
    let inline: Bool
    let wide: Bool
    let runCommand: (String) -> Void
    let openApp: (String) -> Void

    var body: some View {
        let apps = Dictionary(uniqueKeysWithValues: snapshot.apps.lazy.map { ($0.pid, $0) })
        let windows = Dictionary(grouping: snapshot.windows, by: \.display)
        if snapshot.displays.isEmpty && windows.isEmpty {
            InventoryEmpty(title: "No displays shared", section: .displays)
        } else {
            LazyVStack(alignment: .leading, spacing: inline ? 6 : 8) {
                if let map = DisplayMap(snapshot.displays) {
                    map.frame(height: inline ? 90 : wide ? 174 : 144)
                        .id("displayMap")
                }
                ForEach(snapshot.displays) { display in
                    header(display).id("display-\(display.id)")
                    windowList(windows[display.id] ?? [], apps: apps)
                }
                if let unknown = windows[0] {
                    Text("Unknown display").font(.headline).padding(.top, 8)
                        .accessibilityAddTraits(.isHeader).id("display-0")
                    windowList(unknown, apps: apps)
                }
            }
            .scrollTargetLayout()
        }
    }

    private func header(_ display: MacSnapshot.Display) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 10))
        return layout {
            VStack(alignment: .leading, spacing: 2) {
                Text("Display \(display.id)").font(inline ? .subheadline.bold() : .headline)
                if display.primary || display.active == true {
                    Text(display.role).font(.caption.weight(.semibold))
                        .foregroundStyle(display.active == true ? Color.mercury : .porcelain)
                }
            }
            if !typeSize.isAccessibilitySize { Spacer(minLength: 0) }
            Text(verbatim: display.resolution)
                .font((inline ? Font.footnote : .subheadline).monospacedDigit()).foregroundStyle(.secondary)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, inline ? 4 : 10).padding(.horizontal, 4)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("display-\(display.id)")
    }

    @ViewBuilder private func windowList(_ windows: [MacSnapshot.Window], apps: [Int: MacSnapshot.App]) -> some View {
        if windows.isEmpty {
            Text("No shared windows").font(.subheadline).foregroundStyle(.secondary).padding(.horizontal, 4)
        } else {
            ForEach(windows) { window in
                if let app = apps[window.pid] {
                    let selected = selectedWindow == window.id
                    VStack(spacing: 6) {
                        Button {
                            if inline {
                                withAnimation(reduced ? nil : .snappy(duration: 0.25)) {
                                    selectedWindow = selected ? nil : window.id
                                }
                            } else {
                                openApp(app.groupID)
                            }
                        } label: {
                            windowLabel(window, app: app, selected: selected)
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint(selected ? "Hide app controls" : "Show app controls")
                        .accessibilityIdentifier("window-\(window.id)")
                        if selected, let group = snapshot.appGroups.first(where: { $0.id == app.groupID }) {
                            AppDetails(group: group, truncated: snapshot.truncated, runCommand: runCommand)
                                .transition(reduced ? .identity : .opacity)
                        }
                    }
                    .id("window-\(window.id)")
                }
            }
        }
    }

    private func windowLabel(_ window: MacSnapshot.Window, app: MacSnapshot.App, selected: Bool) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
            : AnyLayout(HStackLayout(spacing: 10))
        return layout {
            AppIcon(app: app, size: inline ? 32 : 38).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(app.name).font(inline ? .footnote.weight(.semibold) : .body.weight(.medium))
                Text(window.minimized ? "\(window.label) · Minimized" : window.label)
                    .font(inline ? .caption : .footnote).foregroundStyle(.secondary)
                if app.frontmost {
                    Text("In front").font(.caption.weight(.semibold)).foregroundStyle(Color.mercury)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            if !typeSize.isAccessibilitySize {
                Spacer(minLength: 0)
                Image(systemName: inline ? (selected ? "chevron.up" : "chevron.down") : "chevron.right")
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary).accessibilityHidden(true)
            }
        }
        .padding(.vertical, inline ? 6 : 10).padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
        .inventoryTile(highlight: selected)
        .contentShape(.rect(cornerRadius: 18))
    }
}

private extension MacSnapshot.Display {
    var resolution: String { "\(width) × \(height)" }

    var role: String {
        if primary { return active == true ? "Main · Active" : "Main" }
        return active == true ? "Active" : ""
    }
}

private struct DisplayMap: View {
    private struct Screen: Identifiable {
        let display: MacSnapshot.Display
        let frame: CGRect
        var id: Int { display.id }
    }

    private let screens: [Screen]
    private let bounds: CGRect

    init?(_ displays: [MacSnapshot.Display]) {
        var screens: [Screen] = []
        var bounds = CGRect.null
        for display in displays {
            // The desktop origins are points, but the reported resolutions
            // are pixels. Never invent positions for older Mac snapshots.
            let scale = CGFloat(display.scale ?? 1)
            guard let x = display.x, let y = display.y, display.width > 0, display.height > 0, scale > 0 else { return nil }
            let frame = CGRect(x: CGFloat(x), y: CGFloat(y),
                               width: CGFloat(display.width) / scale, height: CGFloat(display.height) / scale)
            bounds = bounds.union(frame)
            screens.append(Screen(display: display, frame: frame))
        }
        guard !screens.isEmpty else { return nil }
        self.screens = screens
        self.bounds = bounds
    }

    var body: some View {
        GeometryReader { geometry in
            let size = geometry.size
            let fit = min(size.width / bounds.width, size.height / bounds.height)
            ForEach(screens) { screen in
                monitor(screen.display)
                    .frame(width: screen.frame.width * fit, height: screen.frame.height * fit)
                    .position(x: size.width / 2 + (screen.frame.midX - bounds.midX) * fit,
                              y: size.height / 2 + (screen.frame.midY - bounds.midY) * fit)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Display arrangement")
        .accessibilityValue(screens.map { screen in
            "Display \(screen.id), x \(screen.frame.minX.formatted()), y \(screen.frame.minY.formatted())"
        }.joined(separator: ". "))
        .accessibilityIdentifier("displayMap")
    }

    private func monitor(_ display: MacSnapshot.Display) -> some View {
        let active = display.active == true
        let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
        return shape.fill(Color.obsidian)
            .overlay(shape.fill(.linearGradient(
                colors: [Color.mercury.opacity(active ? 0.36 : 0.15), .porcelain.opacity(0.05)],
                startPoint: .topLeading, endPoint: .bottomTrailing)))
            .overlay(shape.strokeBorder(active ? Color.mercury : .porcelain.opacity(0.38), lineWidth: active ? 2 : 1))
            .overlay(alignment: .top) {
                if display.primary { Capsule().fill(Color.porcelain).frame(width: 22, height: 3).padding(.top, 5) }
            }
            .overlay {
                ViewThatFits {
                    VStack(spacing: 2) {
                        Text("Display \(display.id)").font(.subheadline.bold())
                        Text(verbatim: display.resolution).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    .fixedSize().padding(12)
                    Text(display.id, format: .number).font(.headline).fixedSize().padding(8)
                    Color.clear
                }
            }
            .clipShape(shape)
            .padding(2)
    }
}
