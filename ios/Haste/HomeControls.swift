import SwiftUI

struct DeviceHeader<Actions: View>: View {
    @EnvironmentObject private var remote: Remote
    @Binding var reviewBeforeSending: Bool
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "laptopcomputer")
                .font(.title3.weight(.medium))
                .foregroundStyle(remote.connected ? Color.mercury : .secondary)
                .frame(width: 44, height: 44)
                .background(Color.mercury.opacity(0.1), in: .rect(cornerRadius: 15))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(remote.computer ?? "Mac")
                    .font(.headline).lineLimit(1).minimumScaleFactor(0.75).truncationMode(.middle)
                    .accessibilityIdentifier("computer")
                HStack(spacing: 6) {
                    Circle().fill(remote.connected ? Color.mint : .orange).frame(width: 6, height: 6)
                    Text(remote.connected ? "Connected" : "Disconnected")
                        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                        .lineLimit(1).minimumScaleFactor(0.65)
                        .accessibilityIdentifier("connection")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)

            HStack(spacing: 8) {
                if !remote.connected {
                    Button("Reconnect", systemImage: "arrow.clockwise") { remote.reconnect() }
                        .accessibilityIdentifier("reconnect")
                }
                actions()
                SettingsButton(reviewBeforeSending: $reviewBeforeSending)
            }
            .buttonStyle(HeaderButtonStyle())
        }
    }
}

/// Matches the Mac tile across the header, so the pill stays the brightest control.
struct HeaderButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityReduceMotion) private var reduced

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 15, style: .continuous)
        configuration.label
            .labelStyle(.iconOnly)
            .font(.title3.weight(.medium))
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .foregroundStyle(Color.porcelain.opacity(configuration.isPressed ? 1 : 0.8))
            .frame(width: 44, height: 44)
            .background(.white.opacity(configuration.isPressed ? 0.16 : 0.07), in: shape)
            .overlay { shape.strokeBorder(.white.opacity(0.08)) }
            .contentShape(shape)
            .hoverEffect(.highlight)
            .opacity(enabled ? 1 : 0.4)
            .scaleEffect(configuration.isPressed && !reduced ? 0.94 : 1)
            .animation(reduced ? nil : .snappy(duration: 0.18), value: configuration.isPressed)
    }
}

struct SettingsButton: View {
    @Binding var reviewBeforeSending: Bool
    @State private var showingSettings = false

    var body: some View {
        Button("Settings", systemImage: "gearshape") { showingSettings = true }
            .buttonStyle(HeaderButtonStyle())
            .accessibilityIdentifier("voiceSettings")
            .sheet(isPresented: $showingSettings) {
                VoiceSettings(reviewBeforeSending: $reviewBeforeSending)
            }
    }
}

private struct VoiceSettings: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dismiss) private var dismiss
    @Binding var reviewBeforeSending: Bool
    @State private var confirmingForget = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Toggle("Review before sending", isOn: $reviewBeforeSending)
                        .accessibilityIdentifier("reviewBeforeSending")
                } header: {
                    Text("Voice")
                } footer: {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(reviewBeforeSending
                             ? "Check your words and tap Send after speaking."
                             : "Hold and release to send, or tap to start and tap again to send. Slide up to cancel.")
                        Text("This applies to spoken commands and dictation. Typing and edits wait for Send. Shortcuts and suggestions run when tapped. Audio stays on this iPhone.")
                    }
                }

                Section {
                    if remote.connected {
                        LabeledContent("Remote controls", value: remote.expanded ? "On" : "Off")
                            .accessibilityIdentifier("remoteAccess")
                        LabeledContent("App control", value: remote.apps ? "On" : "Off")
                            .accessibilityIdentifier("appsAccess")
                        LabeledContent("Dictation", value: remote.dictation ? "On" : "Off")
                            .accessibilityIdentifier("dictationAccess")
                        LabeledContent("Desktop intelligence", value: remote.intelligence ? "On" : "Off")
                            .accessibilityIdentifier("intelligenceAccess")
                    } else if remote.paired {
                        Label("Disconnected", systemImage: "wifi.slash")
                    } else {
                        Label("No Mac paired", systemImage: "laptopcomputer")
                    }
                } header: {
                    Text("Mac access")
                } footer: {
                    if remote.connected {
                        Text("On your Mac, open Haste → Settings → iPhone to change access.")
                    } else if remote.paired {
                        Text(Remote.sharingHelp)
                    } else {
                        Text("On your Mac, open Haste → Settings → iPhone to get started.")
                    }
                }

                if remote.connected {
                    Section {
                        LabeledContent("Brave background tabs", value: remote.braveTabs.label)
                            .accessibilityIdentifier("braveTabsStatus")
                    } header: {
                        Text("Browser")
                    } footer: {
                        Text(remote.braveTabs.help)
                            .accessibilityIdentifier("braveTabsHelp")
                    }
                }

                Section("What you can ask") {
                    Label("Pairing includes greetings, microphone checks and Discover.",
                          systemImage: "waveform")
                    Label("With Remote controls, see apps, displays and tasks. Arrange windows and control playback. For player access, open Haste → Settings → Media on your Mac. Spotify covers load from Spotify.",
                          systemImage: "macwindow")
                    Label("App control lets you open, show or minimize an app by name. Open and Show bring the app to the front.",
                          systemImage: "square.grid.2x2")
                    Label("With Dictation on, speech goes into the selected Mac text field. Keep it selected and send within three minutes. Outside a field, speak normally to ask or give commands. Start with “Haste” to do that anywhere.",
                          systemImage: "waveform")
                    Label("Typed requests stay commands or questions. Say or type “Dictate” first to require a text field, even for words that start with “Haste”.",
                          systemImage: "text.alignleft")
                    Label("Desktop intelligence answers questions and starts tasks. Review sensitive actions, including closing or quitting apps, on your Mac.",
                          systemImage: "sparkles")
                    Label("With Desktop intelligence, ask Grok or ChatGPT in an open tab. Connect your browser in Haste → Settings → Browser on your Mac and allow JavaScript from Apple Events. Neither chat nor dictation needs Haste Tabs.",
                          systemImage: "globe")
                    Label("For answers, set up a provider in Haste on your Mac. Questions use recent conversation, not your desktop.",
                          systemImage: "lock")
                }
                .font(.subheadline)

                if remote.paired {
                    Section {
                        Button("Forget Mac", systemImage: "trash", role: .destructive) { confirmingForget = true }
                            .accessibilityIdentifier("forget")
                            .confirmationDialog("Forget \(remote.computer ?? "this Mac")?", isPresented: $confirmingForget,
                                                titleVisibility: .visible) {
                                Button("Forget Mac", role: .destructive) {
                                    dismiss()
                                    remote.forget()
                                }
                            } message: {
                                Text(remote.connected ? "You’ll need to pair again to use this Mac." :
                                     "Also remove this iPhone in Haste → Settings → iPhone on your Mac.")
                            }
                    }
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                Button("Done") { dismiss() }.accessibilityIdentifier("doneVoiceSettings")
            }
        }
    }
}

struct ComputerOverview: View {
    @EnvironmentObject private var remote: Remote
    let wide: Bool
    @Binding var section: RemoteSection

    var body: some View {
        if remote.connected && remote.expanded {
            if let error = remote.snapshotError {
                Button { remote.refresh() } label: { Label(error, systemImage: "arrow.clockwise") }
                    .font(.footnote).foregroundStyle(.secondary)
                    .accessibilityHint("Refresh Mac activity")
            } else if let snapshot = remote.snapshot {
                let prefix = snapshot.truncated ? "≥" : ""
                let front = snapshot.apps.first(where: \.frontmost)
                let approval = snapshot.tasks.contains { $0.state == "approval" }
                HStack(spacing: wide ? 10 : 4) {
                    item(.apps, "macwindow", front?.name ?? "\(prefix)\(snapshot.appCount) apps",
                         title: front == nil ? "Running" : "In front", id: "activeApp", app: front)
                    if wide {
                        item(.apps, "rectangle.on.rectangle", "\(prefix)\(snapshot.windows.count)",
                             title: "Windows", id: "activeWindows")
                    }
                    item(.displays, "display", "\(prefix)\(snapshot.displays.count)",
                         title: "Displays", id: "activeDisplays")
                    item(.tasks, approval ? "hand.raised.fill" : "checklist", "\(prefix)\(snapshot.tasks.count)",
                         title: approval ? "Needs approval" : "Tasks", id: "activeTasks")
                        .foregroundStyle(approval ? Color.orange : .porcelain)
                }
                .buttonStyle(.plain).privacySensitive()
                .padding(.horizontal, wide ? 6 : 0)
            } else {
                ProgressView().controlSize(.small).accessibilityLabel("Reading Mac activity")
            }
        }
    }

    private func item(_ destination: RemoteSection, _ symbol: String, _ value: String,
                      title: String, id: String, app: MacSnapshot.App? = nil) -> some View {
        Button { section = destination } label: {
            VStack(alignment: .leading, spacing: 7) {
                if wide {
                    Label(title, systemImage: symbol)
                        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
                HStack(spacing: 6) {
                    if let app { AppIcon(app: app, size: wide ? 24 : 28) }
                    else if !wide { Image(systemName: symbol).foregroundStyle(.secondary) }
                    Text(value).truncationMode(.middle)
                }
                .font(wide ? .headline : .subheadline.weight(.medium))
                .monospacedDigit()
            }
            .lineLimit(1).minimumScaleFactor(0.78)
            .padding(.horizontal, wide ? 12 : 6)
            .frame(minWidth: 44, maxWidth: wide ? .infinity : nil, minHeight: wide ? 76 : 44, alignment: .leading)
            .background(.white.opacity(wide ? 0.05 : 0), in: .rect(cornerRadius: 20))
            .contentShape(.rect)
        }
        .accessibilityLabel("\(title): \(value)")
        .accessibilityIdentifier(id)
    }
}

struct Shortcuts: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let wide: Bool
    let runCommand: (String) -> Void

    var body: some View {
        Group {
            if remote.canOpenBraveTab {
                Button { runCommand(braveCommand) } label: {
                    if typeSize > .large {
                        Image(systemName: "plus.rectangle.on.rectangle")
                    } else {
                        Label("Brave tab", systemImage: "plus.rectangle.on.rectangle")
                            .lineLimit(1).minimumScaleFactor(0.75)
                    }
                }
                .accessibilityLabel("New Brave tab")
                .accessibilityIdentifier("shortcut-brave")
            }
            if remote.expanded {
                if wide && typeSize <= .large { listApps }
                speakerButtons
                moreCommands
            }
        }
        .disabled(!remote.connected || remote.busy)
    }

    private var speakerButtons: some View {
        Group {
            Button("Mute speakers", systemImage: "speaker.slash.fill") { runCommand("Mute speakers") }
                .accessibilityIdentifier("shortcut-mute")
            Button("Unmute speakers", systemImage: "speaker.wave.2.fill") { runCommand("Unmute speakers") }
                .accessibilityIdentifier("shortcut-unmute")
        }
        .labelStyle(.iconOnly).buttonBorderShape(.circle)
    }

    private var listApps: some View {
        Button("List apps", systemImage: "square.grid.2x2") { runCommand("List apps") }
            .lineLimit(1).minimumScaleFactor(0.7)
            .accessibilityIdentifier("shortcut-apps")
    }

    private var moreCommands: some View {
        Menu {
            if !wide || typeSize > .large { listApps }
            Button("How many displays?", systemImage: "display") { runCommand("How many displays?") }
            Button("What’s playing?", systemImage: "music.note") { runCommand("What’s playing?") }
            if let snapshot = remote.snapshot, remote.snapshotError == nil {
                if !snapshot.truncated, let front = snapshot.appGroups.first(where: { $0.app.frontmost }),
                   front.instances == 1, front.windows.count == 1 {
                    Menu("Arrange \(front.app.name)", systemImage: "macwindow") {
                        LayoutCommands(app: front.app.name, runCommand: runCommand)
                    }
                }
                if snapshot.apps.contains(where: { $0.name == "Spotify" }) { playback("Spotify") }
                if snapshot.apps.contains(where: { $0.name == "Music" || $0.name == "Apple Music" }) {
                    playback("Apple Music")
                }
            }
        } label: {
            Label("More commands", systemImage: "ellipsis")
        }
        .labelStyle(.iconOnly).buttonBorderShape(.circle)
        .accessibilityIdentifier("moreCommands")
    }

    private func playback(_ player: String) -> some View {
        Section(player) {
            Button("Pause", systemImage: "pause.fill") { runCommand("Pause \(player)") }
            Button("Resume", systemImage: "play.fill") { runCommand("Resume \(player)") }
            Button("Next track", systemImage: "forward.end.fill") { runCommand("Next track in \(player)") }
        }
    }
}

struct Notice: View {
    let message: String
    var identifier = "notice"

    var body: some View {
        Label(message, systemImage: "info.circle")
            .font(.subheadline).foregroundStyle(.secondary)
            .padding(.vertical, 10)
            .accessibilityIdentifier(identifier)
    }
}
