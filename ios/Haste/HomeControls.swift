import SwiftUI

struct DeviceHeader<Actions: View>: View {
    @EnvironmentObject private var remote: Remote
    let title: String
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 10) {
            Text(title)
                .font(.largeTitle.bold())
                .lineLimit(1).minimumScaleFactor(0.64)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 3) {
                Text(remote.computer ?? "Mac")
                    .font(.subheadline.weight(.medium)).lineLimit(1).minimumScaleFactor(0.8).truncationMode(.middle)
                    .accessibilityIdentifier("computer")
                HStack(spacing: 5) {
                    Circle().fill(remote.connected ? Color.mint : .orange).frame(width: 6, height: 6)
                    Text(remote.connected ? "Connected" : "Disconnected")
                        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                        .lineLimit(1).minimumScaleFactor(0.7)
                        .accessibilityIdentifier("connection")
                }
            }
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            if !remote.connected {
                Button("Reconnect", systemImage: "arrow.clockwise") { remote.reconnect() }
                    .buttonStyle(HeaderButtonStyle())
                    .accessibilityIdentifier("reconnect")
            }
            actions()
        }
    }
}

struct ShortcutStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(Color.porcelain.opacity(configuration.isPressed ? 0.14 : 0), in: .capsule)
            .contentShape(.rect)
            .opacity(enabled ? 1 : 0.4)
    }
}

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
            .background(Color.porcelain.opacity(configuration.isPressed ? 0.16 : 0.07), in: shape)
            .overlay { shape.strokeBorder(Color.porcelain.opacity(0.08)) }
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
            .onAppear {
                #if DEBUG
                if ProcessInfo.processInfo.arguments.contains("-preview-settings") {
                    showingSettings = true
                }
                #endif
            }
    }
}

struct VoiceSettings: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dismiss) private var dismiss
    @Binding var reviewBeforeSending: Bool
    @AppStorage("hapticsEnabled") private var hapticsEnabled = true
    @AppStorage("showLiveWords") private var showLiveWords = true
    @AppStorage("activityAlerts") private var activityAlerts = true
    @AppStorage("dockPlacement") private var placement = DockPlacement.automatic
    #if HASTE_PUSH
    @EnvironmentObject private var push: ActivityPush
    #endif
    @State private var confirmingForget = false

    private var appVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—"
    }

    private var macHint: String? {
        if !remote.paired {
            return "Open Haste → Settings → iPhone on your Mac to pair."
        }
        if !remote.connected {
            return Remote.sharingHelp
        }
        let anyAccessOff = !remote.expanded || !remote.apps || !remote.dictation || !remote.intelligence
        if anyAccessOff {
            return "Change permissions in Mac Settings → iPhone."
        }
        if remote.braveTabs != .ready {
            return remote.braveTabs.help
        }
        return nil
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    macCard
                    if remote.paired {
                        NavigationLink {
                            ProfileView()
                        } label: {
                            HStack {
                                Label("Profile", systemImage: "person.crop.circle")
                                Spacer()
                                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                            }
                            .font(.body.weight(.medium))
                            .padding(16)
                            .background(Color.porcelain.opacity(0.055), in: .rect(cornerRadius: 20))
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("settingsProfile")
                        PrivateRouteSettings()
                    }
                    preferencesCard
                    if remote.paired {
                        activityCard
                        forgetButton
                    }
                    Text("Haste \(appVersion)")
                        .font(.caption)
                        .foregroundStyle(.secondary.opacity(0.7))
                        .padding(.top, 4)
                }
                .padding(.horizontal, 18)
                .padding(.top, 12)
                .padding(.bottom, 24)
            }
            .background {
                ZStack {
                    Color.obsidian
                    RadialGradient(colors: [.mercury.opacity(0.11), .clear],
                                   center: UnitPoint(x: 0.5, y: 0.05), startRadius: 0, endRadius: 340)
                }
                .ignoresSafeArea()
            }
            .toolbar(.hidden, for: .navigationBar)
            .safeAreaInset(edge: .top, spacing: 0) {
                HStack {
                    Text("Settings").font(.title2.bold()).accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button("Done") { dismiss() }
                        .fontWeight(.semibold).frame(minHeight: 44)
                        .accessibilityIdentifier("doneVoiceSettings")
                }
                .padding(.horizontal, 22).padding(.vertical, 8)
                .background(.regularMaterial)
            }
        }
        .foregroundStyle(Color.porcelain)
    }

    private var macCard: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                Image(systemName: "laptopcomputer")
                    .font(.title3.weight(.medium))
                    .foregroundStyle(remote.connected ? Color.mercury : .secondary)
                    .frame(width: 42, height: 42)
                    .background(Color.mercury.opacity(remote.connected ? 0.14 : 0.06), in: .rect(cornerRadius: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text(remote.computer ?? "No Mac paired")
                        .font(.headline)
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        Circle()
                            .fill(remote.connected ? Color.mint : remote.paired ? Color.orange : .secondary)
                            .frame(width: 6, height: 6)
                        Text(remote.connected ? "Connected" : remote.paired ? "Disconnected" : "Not paired")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 8)
                if remote.paired && !remote.connected {
                    Button("Reconnect") { remote.reconnect() }
                        .font(.caption.weight(.semibold))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 7)
                        .background(Color.mercury.opacity(0.18), in: Capsule())
                        .foregroundStyle(Color.porcelain)
                }
            }

            if remote.connected {
                let columns = [GridItem(.adaptive(minimum: 112), spacing: 8)]
                LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                    accessBadge("Remote", on: remote.expanded, id: "remoteAccess")
                    accessBadge("Apps", on: remote.apps, id: "appsAccess")
                    accessBadge("Dictation", on: remote.dictation, id: "dictationAccess")
                    accessBadge("Intelligence", on: remote.intelligence, id: "intelligenceAccess")
                    if let allowed = remote.profileAccess {
                        accessBadge("Profile", on: allowed, id: "profileAccess")
                    }
                    accessBadge(remote.braveTabs == .ready ? "Brave" : "Brave off",
                                on: remote.braveTabs == .ready, id: "braveTabsStatus")
                }
            }

            if let hint = macHint {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("braveTabsHelp")
            }
        }
        .padding(16)
        .background(Color.porcelain.opacity(0.055), in: .rect(cornerRadius: 20))
        .overlay {
            RoundedRectangle(cornerRadius: 20).strokeBorder(Color.porcelain.opacity(0.08))
        }
    }

    private func accessBadge(_ title: String, on: Bool, id: String) -> some View {
        HStack(spacing: 6) {
            Circle()
                .fill(on ? Color.mint : Color.porcelain.opacity(0.24))
                .frame(width: 6, height: 6)
            Text(title)
                .font(.caption.weight(.medium))
                .foregroundStyle(on ? Color.porcelain : .secondary)
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(Color.porcelain.opacity(on ? 0.06 : 0.025), in: .rect(cornerRadius: 11))
        .overlay {
            RoundedRectangle(cornerRadius: 11).strokeBorder(Color.porcelain.opacity(on ? 0.08 : 0.04))
        }
        .accessibilityLabel(title)
        .accessibilityValue(on ? "On" : "Off")
        .accessibilityIdentifier(id)
    }

    private var preferencesCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                Toggle("Review before sending", isOn: $reviewBeforeSending)
                    .tint(Color.mercury)
                    .accessibilityIdentifier("reviewBeforeSending")
                Text(reviewBeforeSending
                     ? "Check your words and tap Send. Audio stays on this iPhone."
                     : "Hold to talk, release to send. Audio stays on this iPhone.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(16)

            Divider().overlay(Color.porcelain.opacity(0.08)).padding(.horizontal, 16)

            VStack(alignment: .leading, spacing: 6) {
                Toggle("Show live words", isOn: $showLiveWords)
                    .tint(Color.mercury)
                    .accessibilityIdentifier("showLiveWords")
                Text("Preview dictation in the pill when your Mac confirms a text field. Never on the Lock Screen or Dynamic Island.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(16)

            Divider().overlay(Color.porcelain.opacity(0.08)).padding(.horizontal, 16)

            VStack(alignment: .leading, spacing: 6) {
                Toggle("Haptics", isOn: $hapticsEnabled)
                    .tint(Color.mercury)
                    .accessibilityIdentifier("hapticsEnabled")
                Text("Subtle feedback when talking, navigating, and finishing tasks.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(16)

            Divider().padding(.horizontal, 16)
            VStack(alignment: .leading, spacing: 10) {
                Text("Navigation").font(.headline)
                Picker("Navigation", selection: $placement) {
                    ForEach(DockPlacement.allCases, id: \.self) { Text($0.rawValue) }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("dockPlacement")
                Text("Automatic puts navigation on the side when Duo is closed and at the bottom otherwise. Tap Machines for the remote or swipe up for all controls.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .padding(16)
        }
        .background(Color.porcelain.opacity(0.055), in: .rect(cornerRadius: 20))
        .overlay {
            RoundedRectangle(cornerRadius: 20).strokeBorder(Color.porcelain.opacity(0.08))
        }
    }

    private var activityCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Activity").font(.headline)
            if remote.connected, let allowed = remote.activityAccess {
                HStack {
                    accessBadge("View Activity", on: allowed, id: "activityAccess")
                    accessBadge("Direct work", on: remote.direct, id: "directAccess")
                }
            }
            Text("View Activity shares session titles, projects, models, workers, progress, reported test counts and any shared pull requests. No transcripts or logs.")
            Text("Direct work lets you answer questions, send follow-ups and stop a turn if the session allows it. Approvals stay on your Mac.")
            Text(remote.connected && remote.activityAccess == nil
                 ? "Update Haste on your Mac to use Activity."
                 : "Change access in Haste → Settings → iPhone on your Mac.")
            Divider()
            Toggle("Activity alerts", isOn: $activityAlerts)
                .font(.body).foregroundStyle(Color.porcelain).tint(Color.mercury)
                .accessibilityIdentifier("activityAlerts")
            Text("Show cards for questions, failures and finished work while Haste is open.")
            #if HASTE_PUSH
            Divider()
            Toggle("Lock Screen notifications", isOn: Binding(get: { push.optedIn }, set: push.setOptIn))
                .font(.body).foregroundStyle(Color.porcelain).tint(Color.mercury)
                .disabled(!push.optedIn && !remote.supportsPush)
                .accessibilityIdentifier("activityPush")
            Text("Your Mac sends status updates through Apple’s sandbox. Titles, questions and answers stay private. Unlock to review. Track individual tasks from Activity.")
            if push.denied {
                Button("Allow notifications in iPhone Settings") {
                    if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                        UIApplication.shared.open(url)
                    }
                }.foregroundStyle(Color.lilac)
            }
            if !remote.connected {
                Text("Reconnect to your Mac to sync notifications.")
            } else if remote.activityAccess == false {
                Text("Allow View Activity on your Mac to use notifications.")
            } else if !remote.supportsPush {
                Text("Use a notification-enabled build of Haste on your Mac.")
            } else if let status = push.status {
                Text(status).accessibilityIdentifier("activityPushStatus")
            }
            #endif
        }
        .font(.subheadline).foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .padding(16).background(Color.porcelain.opacity(0.055), in: .rect(cornerRadius: 20))
    }

    private var forgetButton: some View {
        Button(role: .destructive) {
            confirmingForget = true
        } label: {
            Label("Forget Mac", systemImage: "trash")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(Color.red)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 14)
                .background(Color.red.opacity(0.11), in: .rect(cornerRadius: 16))
                .overlay {
                    RoundedRectangle(cornerRadius: 16).strokeBorder(Color.red.opacity(0.22))
                }
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("forget")
        .confirmationDialog("Forget \(remote.computer ?? "this Mac")?", isPresented: $confirmingForget,
                            titleVisibility: .visible) {
            Button("Forget Mac", role: .destructive) {
                dismiss()
                remote.forget()
            }
        } message: {
            Text(remote.connected ? "You’ll need to pair again to use this Mac." :
                 "Also remove this iPhone in Mac Settings → iPhone.")
        }
    }
}

struct ComputerOverview: View {
    let snapshot: MacSnapshot
    let open: (RemoteSection) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Divider()
            Button { open(.displays) } label: {
                VStack(alignment: .leading, spacing: 10) {
                    heading("Displays", count: snapshot.displays.count)
                    ForEach(snapshot.displays) { display in
                        HStack(spacing: 12) {
                            Image(systemName: display.primary ? "laptopcomputer" : "display")
                                .font(.title2).frame(width: 34)
                            VStack(alignment: .leading, spacing: 3) {
                                Text("Display \(display.id)").font(.subheadline.weight(.medium))
                                Text(display.role.isEmpty ? display.resolution : "\(display.resolution) · \(display.role)")
                                    .font(.footnote).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }
            .accessibilityIdentifier("activeDisplays")
            Divider().padding(.top, 8)
            Button { open(.tasks) } label: {
                heading("Mac tasks", count: snapshot.tasks.count)
                if snapshot.tasks.contains(where: { $0.state == "approval" }) {
                    Label("Needs approval", systemImage: "hand.raised.fill").foregroundStyle(.orange).font(.footnote)
                }
            }
            .accessibilityIdentifier("activeTasks")
        }
        .buttonStyle(.plain)
    }

    private func heading(_ title: String, count: Int) -> some View {
        HStack {
            Text(title).font(.headline)
            Spacer()
            Text("\(snapshot.truncated ? "≥" : "")\(count)").font(.subheadline).foregroundStyle(.secondary)
            Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
        }
        .frame(minHeight: 44).contentShape(.rect)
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
