import SwiftUI

struct MachineRemote: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let compact: Bool
    let openMachines: () -> Void
    let openApps: () -> Void
    let typeRequest: () -> Void
    let runCommand: (String) -> Void
    @State private var showingBrave = false

    private var authorized: Bool { remote.connected && remote.expanded }
    private var inventory: MacSnapshot? {
        authorized && remote.snapshotError == nil ? remote.snapshot : nil
    }

    var body: some View {
        let groups = inventory?.appGroups ?? []
        let players = ["Spotify", "Apple Music"].filter { name in
            groups.contains { $0.instances == 1 && $0.app.playerName == name }
        }
        VStack(alignment: .leading, spacing: 0) {
            if compact {
                HStack(spacing: 8) {
                    if authorized {
                        commands(groups, players: players)
                    } else {
                        machine
                    }
                    Spacer(minLength: 0)
                    Button(action: openMachines) {
                        HStack(spacing: 5) {
                            Text("Machines")
                            Image(systemName: "arrow.up.right").accessibilityHidden(true)
                        }
                        .font(.subheadline.weight(.semibold)).foregroundStyle(Color.lilac)
                        .frame(minHeight: 44).contentShape(.rect)
                    }
                    .layoutPriority(1)
                    .accessibilityIdentifier("openMachines")
                }
                .lineLimit(1).minimumScaleFactor(0.8)
                Divider().padding(.top, 4)
            } else if authorized {
                HStack {
                    Text("Now playing").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    commands(groups, players: players)
                }
            }
            if authorized {
                VStack(spacing: 4) {
                    ForEach(players, id: \.self) { player in
                        MachinePlayer(player: player, runCommand: runCommand)
                    }
                    if players.isEmpty, inventory != nil {
                        Text("Open Spotify or Music on your Mac to control playback.")
                            .font(.subheadline).foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    MachineVolume()
                }
                .padding(.top, 10).padding(.bottom, compact ? 5 : 12)
                Divider()
            }
            if !compact && remote.connected && (remote.expanded || remote.apps) {
                appsHeading(groups.count).padding(.top, 12)
            }
            if !remote.connected {
                HStack {
                    Label("\(remote.hostKind) disconnected", systemImage: "wifi.slash").foregroundStyle(.secondary)
                    Spacer()
                    if compact && remote.paired {
                        Button("Reconnect", action: remote.reconnect)
                            .foregroundStyle(Color.lilac).frame(minHeight: 44)
                            .accessibilityIdentifier("machine-reconnect")
                    }
                }
                .font(.subheadline.weight(.medium)).padding(.vertical, 10)
            } else if remote.isPC {
                pcCommands
            } else if !remote.expanded {
                Label("Turn on Remote controls in Mac Settings → Devices.", systemImage: "lock")
                    .font(.subheadline).foregroundStyle(.secondary).padding(.vertical, 16)
            } else if let error = remote.snapshotError {
                Button(action: remote.refresh) { Label(error, systemImage: "arrow.clockwise") }
                    .font(.subheadline).foregroundStyle(.secondary).padding(.vertical, 12)
                    .accessibilityHint("Refresh Mac activity")
            } else if inventory == nil {
                ProgressView().accessibilityLabel("Reading Mac activity")
                    .frame(maxWidth: .infinity, minHeight: 72)
            } else if groups.isEmpty {
                Text("No shared apps.").foregroundStyle(.secondary).padding(.vertical, 16)
            } else {
                shortcuts(groups)
                    .padding(.top, compact ? 9 : 10).padding(.bottom, compact ? 12 : 20)
            }
            if !remote.isPC && remote.connected && (compact || remote.canOpenBraveTab || groups.contains { $0.id == "brave browser" || $0.id == "brave" }) {
                Divider()
                actions.padding(.top, 4)
            }
        }
        .buttonStyle(.plain)
        .foregroundStyle(Color.porcelain)
        .sheet(isPresented: $showingBrave) {
            BraveControls { command in
                showingBrave = false
                runCommand(command)
            }
            .presentationDetents([.medium, .large])
        }
    }

    @ViewBuilder private var pcCommands: some View {
        let commands = remote.pcControls.suggestions
        if commands.isEmpty {
            Notice(message: PCControls.help)
        } else {
            ForEach(commands, id: \.self) { command in
                Button { runCommand(command.command) } label: {
                    Label(command.title, systemImage: command.symbol)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(.rect)
                }
                .disabled(remote.busy)
                .accessibilityHint("Run on your PC")
            }
        }
        if compact {
            Divider()
            Button(action: typeRequest) { actionLabel("Type", symbol: "keyboard") }
                .accessibilityLabel("Type a request")
                .accessibilityIdentifier("keyboard")
        }
    }

    private var machine: some View {
        HStack(spacing: 10) {
            Image(systemName: remote.hostSymbol)
                .overlay(alignment: .bottomTrailing) {
                    Circle().fill(remote.connected ? Color.mint : .orange).frame(width: 8, height: 8)
                        .offset(x: 3, y: 2)
                }
                .accessibilityHidden(true)
            Text(remote.hostName).truncationMode(.middle).privacySensitive()
        }
        .font(.headline)
        .accessibilityElement(children: .combine)
        .accessibilityValue(remote.connected ? "Connected" : "Disconnected")
    }

    private func commands(_ groups: [AppGroup], players: [String]) -> some View {
        Menu {
            Button("List apps", systemImage: "square.grid.2x2") { runCommand("List apps") }
                .accessibilityIdentifier("shortcut-apps")
            Button("How many displays?", systemImage: "display") { runCommand("How many displays?") }
            Button("What’s playing?", systemImage: "music.note") { runCommand("What’s playing?") }
            if inventory?.truncated == false, let front = groups.first(where: { $0.app.frontmost }),
               front.instances == 1, front.windows.count == 1 {
                Menu("Arrange \(front.app.name)", systemImage: "macwindow") {
                    LayoutCommands(app: front.app.name, runCommand: runCommand)
                }
            }
            ForEach(players, id: \.self) { player in
                Section(player) {
                    PlaybackCommands(player: player, playing: nil, runCommand: runCommand)
                }
            }
        } label: {
            if compact {
                HStack(spacing: 5) {
                    machine
                    Image(systemName: "chevron.down").font(.caption2.bold()).foregroundStyle(.secondary)
                }
                .frame(minHeight: 44).contentShape(.rect)
            } else {
                Image(systemName: "ellipsis").font(.headline)
                    .frame(width: 44, height: 44).contentShape(.rect)
            }
        }
        .disabled(remote.busy)
        .accessibilityLabel("More commands")
        .accessibilityValue(compact ? remote.hostName : "")
        .accessibilityIdentifier("moreCommands")
    }

    private func appsHeading(_ count: Int) -> some View {
        Button(action: openApps) {
            HStack(spacing: 6) {
                Text("Running apps").font(.headline)
                Spacer(minLength: 0)
                if let inventory {
                    Text(inventory.truncated ? "At least \(count)" : "All \(count)")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
            }
            .frame(minHeight: 44).contentShape(.rect)
        }
        .accessibilityLabel("Running apps")
        .accessibilityValue(inventory == nil ? "" : (inventory?.truncated == true ? "At least \(count)" : "\(count)"))
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("machine-apps")
    }

    private func shortcuts(_ groups: [AppGroup]) -> some View {
        let large = typeSize.isAccessibilitySize
        let layout = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 0))
        let item = large ? AnyLayout(HStackLayout(spacing: 10)) : AnyLayout(VStackLayout(spacing: 2))
        return layout {
            ForEach(groups.prefix(5)) { group in
                let app = group.app
                let canShow = remote.apps && group.instances == 1
                Button {
                    if canShow { runCommand("Show \(app.name)") }
                    else { openApps() }
                } label: {
                    item {
                        AppIcon(app: app, size: 52)
                        Text(group.id == "brave browser" ? "Brave" : app.name)
                            .font(.footnote.weight(.medium)).lineLimit(large ? nil : 1)
                            .minimumScaleFactor(0.75).truncationMode(.middle)
                    }
                    .frame(maxWidth: .infinity, alignment: large ? .leading : .center).contentShape(.rect)
                }
                .disabled(canShow && remote.busy)
                .accessibilityLabel(canShow ? "Show \(app.name)" : app.name)
                .accessibilityHint(canShow ? "Run on your Mac" : "Browse running apps")
                .accessibilityIdentifier("machine-app-\(app.pid)")
            }
        }
        .padding(.horizontal, large ? 0 : -10).privacySensitive()
    }

    private var actions: some View {
        let large = typeSize.isAccessibilitySize
        let layout = large ? AnyLayout(VStackLayout(spacing: 4)) : AnyLayout(HStackLayout(spacing: 0))
        return layout {
            Button { showingBrave = true } label: { actionLabel("Brave", symbol: "square.on.square") }
                .accessibilityHint("Brave access and window controls")
                .accessibilityIdentifier("machine-brave")
            if remote.canOpenBraveTab {
                if !large { Divider().frame(height: 18) }
                Button { runCommand(braveCommand) } label: { actionLabel("New tab", symbol: "plus") }
                    .disabled(remote.busy)
                    .accessibilityLabel("New Brave tab")
                    .accessibilityIdentifier("shortcut-brave")
            }
            if compact {
                if !large { Divider().frame(height: 18) }
                Button(action: typeRequest) { actionLabel("Type", symbol: "keyboard") }
                    .accessibilityLabel("Type a request")
                    .accessibilityIdentifier("keyboard")
            }
        }
    }

    private func actionLabel(_ text: String, symbol: String) -> some View {
        HStack(spacing: 7) {
            Image(systemName: symbol)
            Text(text).lineLimit(typeSize.isAccessibilitySize ? nil : 1).minimumScaleFactor(0.75)
        }
        .font(.subheadline.weight(.medium))
        .frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect)
    }
}

private struct BraveControls: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dismiss) private var dismiss
    let runCommand: (String) -> Void

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if remote.connected {
                        Text(remote.braveTabs.label).font(.headline)
                        Text(remote.braveTabs.help).foregroundStyle(.secondary)
                        if remote.expanded, remote.snapshotError == nil, let snapshot = remote.snapshot,
                           let brave = snapshot.appGroups.first(where: { $0.id == "brave browser" || $0.id == "brave" }) {
                            AppDetails(group: brave, truncated: snapshot.truncated, runCommand: runCommand)
                                .privacySensitive()
                        }
                    } else {
                        Text("Reconnect to your Mac to check Brave access.").foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(20)
            }
            .navigationTitle("Brave").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
    }
}
