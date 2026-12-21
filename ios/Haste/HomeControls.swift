import SwiftUI

struct DeviceHeader<Actions: View>: View {
    @EnvironmentObject private var remote: Remote
    @State private var confirmingForget = false
    @State private var showingSettings = false
    @Binding var reviewBeforeSending: Bool
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "laptopcomputer")
                .font(.title3.weight(.medium))
                .frame(width: 44, height: 44)
                .background(.white.opacity(0.06), in: .circle)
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

            GlassEffectContainer(spacing: 6) {
                HStack(spacing: 8) {
                    if !remote.connected {
                        Button("Reconnect", systemImage: "arrow.clockwise") { remote.reconnect() }
                            .accessibilityIdentifier("reconnect")
                    }
                    actions()
                    Menu {
                        Button("Voice & Access", systemImage: "slider.horizontal.3") { showingSettings = true }
                            .accessibilityIdentifier("voiceSettings")
                        Divider()
                        Button("Forget Mac", systemImage: "trash", role: .destructive) { confirmingForget = true }
                            .accessibilityIdentifier("forget")
                    } label: {
                        Label("Manage Mac", systemImage: "ellipsis")
                    }
                    .accessibilityIdentifier("deviceMenu")
                    .confirmationDialog("Forget \(remote.computer ?? "this Mac")?", isPresented: $confirmingForget,
                                        titleVisibility: .visible) {
                        Button("Forget Mac", role: .destructive) { remote.forget() }
                    } message: {
                        Text(remote.connected ? "You’ll need to pair again to use this Mac." :
                                "Also remove this iPhone in Haste → Settings → Devices on your Mac.")
                    }
                }
                .labelStyle(.iconOnly).buttonStyle(.glass).buttonBorderShape(.circle).controlSize(.large)
            }
        }
        .sheet(isPresented: $showingSettings) {
            VoiceSettings(reviewBeforeSending: $reviewBeforeSending)
        }
    }
}

private struct VoiceSettings: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dismiss) private var dismiss
    @Binding var reviewBeforeSending: Bool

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
                        Text("Typing, shortcuts and edits always open for review. Audio stays on this iPhone.")
                    }
                }

                Section {
                    if remote.connected {
                        LabeledContent("Remote controls", value: remote.expanded ? "On" : "Off")
                            .accessibilityIdentifier("remoteAccess")
                        LabeledContent("Desktop intelligence", value: remote.intelligence ? "On" : "Off")
                            .accessibilityIdentifier("intelligenceAccess")
                    } else {
                        Label("Reconnect to check access", systemImage: "wifi.slash")
                    }
                } header: {
                    Text("Mac access")
                } footer: {
                    Text("Change access for this iPhone in Haste → Settings → Devices on your Mac.")
                }

                Section("What you can ask") {
                    Label("Pairing includes greetings, microphone checks, Discover and requesting a new Brave tab.",
                          systemImage: "waveform")
                    Label("With Remote controls, view apps, displays and task status, arrange windows and control playback.",
                          systemImage: "macwindow")
                    Label("Desktop intelligence lets you ask questions and start desktop tasks. Review sensitive actions on your Mac.",
                          systemImage: "sparkles")
                    Label("For answers, set up a provider in Haste on your Mac. Questions use recent conversation, not your desktop.",
                          systemImage: "lock")
                }
                .font(.subheadline)
            }
            .navigationTitle("Voice & Access")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                Button("Done") { dismiss() }.accessibilityIdentifier("doneVoiceSettings")
            }
        }
    }
}

struct LatestOutcome: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var collapsed = false
    @State private var copied = false
    let request: String
    let wide: Bool
    let readingHeight: CGFloat
    let compose: (String) -> Void
    let dismiss: () -> Void

    private var reading: Bool { remote.status == "answer" || remote.status == "discover" }

    var body: some View {
        VStack(spacing: 0) {
            Rectangle().fill(.linearGradient(colors: [.mercury.opacity(0.6), .white.opacity(0.1)],
                                             startPoint: .top, endPoint: .bottom))
                .frame(width: 1, height: 18)
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Group {
                        switch remote.status {
                        case "verified": Image(systemName: "checkmark.circle.fill").foregroundStyle(.mint)
                        case "reply": Image(systemName: "waveform").foregroundStyle(Color.mercury)
                        case "answer": Image(systemName: "text.quote").foregroundStyle(Color.mercury)
                        case "discover": Image(systemName: "sparkles").foregroundStyle(Color.mercury)
                        case "blocked": Image(systemName: "hand.raised.fill").foregroundStyle(.orange)
                        case "pending": ProgressView().controlSize(.small)
                        default: Image(systemName: "questionmark.circle.fill").foregroundStyle(.orange)
                        }
                    }
                    .accessibilityHidden(true)
                    Text(remote.status?.capitalized ?? "Unknown")
                        .font(.subheadline.weight(.medium)).accessibilityIdentifier("status")
                    Spacer(minLength: 0)
                    if !remote.busy {
                        if remote.status == "blocked" {
                            Button("Edit", systemImage: "pencil") { compose(request) }
                                .frame(minHeight: 44)
                                .accessibilityIdentifier("editRequest")
                        }
                        if remote.status == "answer", let result = remote.result {
                            Button {
                                UIPasteboard.general.setItems([["public.utf8-plain-text": result]], options: [.localOnly: true])
                                copied = true
                            } label: {
                                Image(systemName: copied ? "checkmark" : "doc.on.doc")
                                    .frame(width: 44, height: 44).contentShape(.circle)
                            }
                            .accessibilityLabel(copied ? "Copied" : "Copy answer")
                            .accessibilityIdentifier("copyAnswer")
                        }
                        if reading {
                            Button { collapsed.toggle() } label: {
                                Image(systemName: collapsed ? "chevron.down" : "chevron.up")
                                    .frame(width: 44, height: 44).contentShape(.circle)
                            }
                            .accessibilityLabel(collapsed ? "Expand" : "Collapse")
                            .accessibilityIdentifier("collapseResult")
                        }
                        Button(action: dismiss) {
                            Image(systemName: "xmark").frame(width: 44, height: 44).contentShape(.circle)
                        }
                        .accessibilityLabel("Dismiss result")
                        .accessibilityIdentifier("dismissResult")
                    }
                }
                .buttonStyle(.plain).font(.footnote.weight(.medium))
                .foregroundStyle(.secondary)
                .frame(minHeight: 44)
                if reading && !collapsed {
                    ViewThatFits(in: .vertical) {
                        contents.fixedSize(horizontal: false, vertical: true)
                        ScrollView { contents }.scrollBounceBehavior(.basedOnSize)
                    }
                    .frame(maxHeight: readingHeight, alignment: .top)
                    .transition(reduced ? .identity : .scale(scale: 0.9, anchor: .top).combined(with: .opacity))
                } else {
                    contents
                }
            }
            .multilineTextAlignment(.leading)
            .padding(.leading, 20).padding(.trailing, 12).padding(.top, 6).padding(.bottom, 20)
            .background(.white.opacity(0.055), in: .rect(cornerRadius: 26))
            .overlay(RoundedRectangle(cornerRadius: 26).strokeBorder(
                .linearGradient(colors: [.mercury.opacity(0.45), .white.opacity(0.08)],
                                startPoint: .top, endPoint: .bottom)))
            .animation(reduced ? nil : .smooth(duration: 0.46), value: remote.result)
            .animation(reduced ? nil : .smooth(duration: 0.32), value: collapsed)
        }
        .padding(.top, 8)
    }

    private var contents: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(request)
                .font(.subheadline).foregroundStyle(.secondary)
                .lineLimit(collapsed ? 1 : nil)
                .accessibilityIdentifier("request").privacySensitive()
            if let result = remote.result {
                Text(result)
                    .font(remote.status == "answer" ? .body : .headline)
                    .lineLimit(collapsed ? 2 : nil)
                    .contentTransition(.opacity)
                    .accessibilityIdentifier("result").privacySensitive()
            }
            if !collapsed && remote.status == "discover" {
                examples
            }
        }
        .padding(.trailing, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var examples: some View {
        let columns = wide && !typeSize.isAccessibilitySize ? 2 : 1
        return LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: columns), spacing: 8) {
            ForEach(remote.examples.enumerated(), id: \.offset) { index, phrase in
                Button { compose(phrase) } label: {
                    HStack {
                        Text(phrase).font(.subheadline.weight(.medium))
                        Spacer(minLength: 2)
                        Image(systemName: "arrow.up.left").font(.caption).foregroundStyle(Color.mercury)
                            .accessibilityHidden(true)
                    }
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .frame(minHeight: 48)
                    .background(.white.opacity(0.06), in: .rect(cornerRadius: 14))
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityHint("Review before sending")
                .accessibilityIdentifier("example-\(index)")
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
                    item(.apps, "macwindow", front?.name ?? "\(prefix)\(snapshot.apps.count) apps",
                         title: front == nil ? "Running" : "In front", id: "activeApp")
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
                      title: String, id: String) -> some View {
        Button { section = destination } label: {
            VStack(alignment: .leading, spacing: 7) {
                if wide {
                    Label(title, systemImage: symbol)
                        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
                HStack(spacing: 6) {
                    if !wide { Image(systemName: symbol).foregroundStyle(.secondary) }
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
    let compose: (String) -> Void

    var body: some View {
        Group {
            Button { compose("Open one new tab in Brave") } label: {
                if typeSize > .large {
                    Image(systemName: "plus.rectangle.on.rectangle")
                } else {
                    Label("Brave tab", systemImage: "plus.rectangle.on.rectangle")
                        .lineLimit(1).minimumScaleFactor(0.75)
                }
            }
            .accessibilityLabel("New Brave tab")
            .accessibilityIdentifier("shortcut-brave")
            if remote.expanded {
                if wide && typeSize <= .large { listApps }
                speakerButtons
                moreCommands
            }
        }
        .disabled(!remote.connected)
    }

    private var speakerButtons: some View {
        Group {
            Button("Mute speakers", systemImage: "speaker.slash.fill") { compose("Mute speakers") }
                .accessibilityIdentifier("shortcut-mute")
            Button("Unmute speakers", systemImage: "speaker.wave.2.fill") { compose("Unmute speakers") }
                .accessibilityIdentifier("shortcut-unmute")
        }
        .labelStyle(.iconOnly).buttonBorderShape(.circle)
    }

    private var listApps: some View {
        Button("List apps", systemImage: "square.grid.2x2") { compose("List apps") }
            .lineLimit(1).minimumScaleFactor(0.7)
            .accessibilityIdentifier("shortcut-apps")
    }

    private var moreCommands: some View {
        Menu {
            if !wide || typeSize > .large { listApps }
            Button("How many displays?", systemImage: "display") { compose("How many displays?") }
            if let snapshot = remote.snapshot, remote.snapshotError == nil {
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
            Button("Pause", systemImage: "pause.fill") { compose("Pause \(player)") }
            Button("Resume", systemImage: "play.fill") { compose("Resume \(player)") }
            Button("Next track", systemImage: "forward.end.fill") { compose("Next track in \(player)") }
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
