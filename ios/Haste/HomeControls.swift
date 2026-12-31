import AVFAudio
import Speech
import SwiftUI

extension MachineFleet {
    func displayName(_ remote: Remote) -> String {
        let label = remote.hostName
        guard machines.contains(where: { $0 !== remote && $0.hostName == label }) else { return label }
        return "\(label) · \(remote.pairingID.uuidString.prefix(4))"
    }
}

struct DeviceHeader<Actions: View>: View {
    @EnvironmentObject private var remote: Remote
    @EnvironmentObject private var fleet: MachineFleet
    let select: (Remote) -> Void
    let add: () -> Void
    let machine: () -> Void
    let settings: () -> Void
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(spacing: 10) {
            Wordmark(connected: remote.connected)
                .frame(maxWidth: 112).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 3) {
                Menu {
                    if fleet.machines.count > 1 {
                        Section("Send new tasks to") {
                            ForEach(fleet.machines, id: \.pairingID) { host in
                                Button {
                                    select(host)
                                } label: {
                                    Label(fleet.displayName(host) + (host.connected ? "" : " · Offline"),
                                          systemImage: host === remote ? "checkmark" : host.hostSymbol)
                                }
                            }
                        }
                        .disabled(remote.commandBusy)
                    }
                    #if DEBUG
                    if !fleet.previewing { Button("Pair another computer", systemImage: "plus", action: add) }
                    #else
                    Button("Pair another computer", systemImage: "plus", action: add)
                    #endif
                    Button("Machines", systemImage: remote.hostSymbol, action: machine)
                    Button("Settings", systemImage: "gearshape", action: settings)
                } label: {
                    HStack(spacing: 7) {
                        Text(fleet.displayName(remote))
                            .font(.subheadline.weight(.medium)).lineLimit(1).minimumScaleFactor(0.8).truncationMode(.middle)
                        Image(systemName: "chevron.down").font(.caption.bold())
                    }
                    .contentShape(Rectangle().inset(by: -12))
                }
                .frame(minHeight: 26)
                .accessibilityHint("Choose where new tasks go or pair another computer")
                .accessibilityIdentifier("computer")
                HStack(spacing: 5) {
                    Circle().fill(remote.connected ? Color.mint : .orange).frame(width: 6, height: 6)
                    if remote.isPC { Text("PC ·").font(.caption.weight(.medium)).foregroundStyle(.secondary) }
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
    @EnvironmentObject private var remote: Remote
    @Binding var reviewBeforeSending: Bool
    @State private var showingSettings = false

    var body: some View {
        Button("Settings", systemImage: "gearshape") { showingSettings = true }
            .buttonStyle(HeaderButtonStyle())
            .accessibilityIdentifier("voiceSettings")
            .sheet(isPresented: $showingSettings) {
                VoiceSettings(reviewBeforeSending: $reviewBeforeSending)
                    .machinePush(remote)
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
    @State private var category: Category = .general
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL

    private enum Category: String, CaseIterable {
        case general = "General"
        case voice = "Voice"
        case intelligence = "Intelligence"
        case devices = "Devices"
        case privacy = "Privacy & permissions"

        var icon: String {
            switch self {
            case .general: "gearshape"
            case .voice: "mic"
            case .intelligence: "sparkles"
            case .devices: "laptopcomputer.and.iphone"
            case .privacy: "lock"
            }
        }
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    switch category {
                    case .general: general
                    case .voice: voice
                    case .intelligence: intelligence
                    case .devices: devices
                    case .privacy: privacy
                    }
                }
                .frame(maxWidth: 560, alignment: .leading)
                .padding(.horizontal, 22)
                .padding(.vertical, 16)
                .frame(maxWidth: .infinity)
            }
            .id(category)
            .scrollBounceBehavior(.basedOnSize)
            .background(Color.obsidian)
            .toolbar(.hidden, for: .navigationBar)
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("Settings").font(.title.bold()).accessibilityAddTraits(.isHeader)
                        Spacer()
                        Button("Done") { dismiss() }
                            .fontWeight(.semibold).frame(minWidth: 44, minHeight: 44)
                            .accessibilityIdentifier("doneVoiceSettings")
                    }
                    Menu {
                        ForEach(Category.allCases, id: \.self) { entry in
                            if entry != .intelligence || (remote.paired && !remote.isPC) {
                                Button(entry.rawValue, systemImage: entry.icon) { category = entry }
                            }
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Label(category.rawValue, systemImage: category.icon)
                            Image(systemName: "chevron.down").font(.caption.bold())
                        }
                        .font(.headline)
                        .foregroundStyle(Color.lilac)
                        .frame(minHeight: 44)
                        .contentShape(.rect)
                    }
                    .accessibilityLabel("Settings category")
                    .accessibilityValue(category.rawValue)
                    .accessibilityIdentifier("settingsCategory")
                }
                .frame(maxWidth: 560)
                .padding(.horizontal, 22)
                .padding(.top, 14)
                .frame(maxWidth: .infinity)
                .background(Color.obsidian)
            }
        }
        .foregroundStyle(Color.porcelain)
        .tint(Color.mercury)
    }

    @ViewBuilder private var general: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Navigation").font(.headline)
            Picker("Navigation", selection: $placement) {
                ForEach(DockPlacement.allCases, id: \.self) { Text($0.rawValue) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("dockPlacement")
            hint("Automatic puts navigation on the right on iPhone Duo and at the bottom on other iPhones.")
        }
        Divider()
        Toggle("Haptics", isOn: $hapticsEnabled)
            .accessibilityIdentifier("hapticsEnabled")
        if remote.paired {
            Divider()
            alerts
        }
        if remote.paired && !remote.isPC {
            Divider()
            NavigationLink {
                ProfileView()
            } label: {
                HStack {
                    Label("Profile", systemImage: "person.crop.circle")
                    Spacer()
                    Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
                }
                .frame(minHeight: 44)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("settingsProfile")
        }
        if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
            hint("Haste \(version)")
        }
    }

    @ViewBuilder private var alerts: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle("Activity alerts", isOn: $activityAlerts)
                .accessibilityIdentifier("activityAlerts")
            hint("Show questions, failures and finished work while Haste is open.")
        }
        #if HASTE_PUSH
        if !remote.isPC {
            Divider()
            notifications
        }
        #endif
    }

    #if HASTE_PUSH
    private var notifications: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle("Lock Screen notifications", isOn: Binding(get: { push.optedIn }, set: push.setOptIn))
                .disabled(!push.optedIn && !remote.supportsPush)
                .accessibilityIdentifier("activityPush")
            hint("Your Mac sends status only through Apple’s sandbox. Unlock to review the task. Follow up opens a draft and never sends it.")
            if push.denied {
                Button("Allow notifications in iPhone Settings") {
                    if let url = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(url) }
                }
                .foregroundStyle(Color.lilac)
                .frame(minHeight: 44)
            }
            if !remote.connected {
                hint("Reconnect to your Mac to sync notifications.")
            } else if remote.activityAccess == false {
                hint("Allow View Activity on your Mac to use notifications.")
            } else if !remote.supportsPush {
                hint("Use a notification-enabled build of Haste on your Mac.")
            } else if let status = push.status {
                hint(status).accessibilityIdentifier("activityPushStatus")
            }
        }
    }
    #endif

    @ViewBuilder private var voice: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle("Review before sending", isOn: $reviewBeforeSending)
                .accessibilityIdentifier("reviewBeforeSending")
            hint(reviewBeforeSending
                 ? "Check your words and tap Send. Audio stays on this iPhone."
                 : "Hold to talk, release to send. Audio stays on this iPhone.")
        }
        Divider()
        VStack(alignment: .leading, spacing: 6) {
            Toggle("Show live words", isOn: $showLiveWords)
                .accessibilityIdentifier("showLiveWords")
            hint(remote.isPC || !remote.paired
                 ? "Preview your words while speaking. Follow-ups always wait for you to tap Send."
                 : "Preview your task while speaking. Dictation appears only after your Mac confirms a text field. Words never appear on the Lock Screen or Dynamic Island.")
        }
        if remote.connected && !remote.isPC {
            Divider()
            access("Dictation", on: remote.dictation, id: "dictationAccess")
            if !remote.dictation {
                hint("On your Mac, open Haste → Settings → Devices → Advanced access and allow Dictation.")
            }
        }
    }

    @ViewBuilder private var intelligence: some View {
        if remote.connected {
            access("Desktop intelligence", on: remote.intelligence, id: "intelligenceAccess")
            if !remote.intelligence {
                hint("On your Mac, open Haste → Settings → Devices → Advanced access and allow Desktop intelligence.")
            }
        } else {
            hostConnection
        }
        Divider()
        Text("AI provider").font(.headline)
        hint("Choose a provider in Haste → Settings → Intelligence on your Mac. Your provider may receive instructions, screenshots and app accessibility data. Dictation and local commands don’t need an account.")
        hint("Desktop context and browser chat require approval on your Mac. Review plans is a separate permission.")
        devicesLink
    }

    @ViewBuilder private var devices: some View {
        hostConnection
        if remote.connected && remote.isPC {
            Divider()
            pcAccess
        } else if remote.connected {
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                if let allowed = remote.reviewPlans {
                    access("Review plans", on: allowed, id: "reviewPlansAccess")
                } else {
                    Text("Review plans").font(.headline)
                    hint("This Mac hasn’t reported plan access. Check your Mac’s settings.")
                }
                hint("Accept or decline shared Haste plans on this iPhone. Sensitive actions still need approval on your Mac.")
                hint("Change permissions in Haste → Settings → Devices on your Mac.")
            }
            Divider()
            access("Remote controls", on: remote.expanded, id: "remoteAccess")
            Divider()
            DisclosureGroup("Advanced access") {
                VStack(alignment: .leading, spacing: 14) {
                    if let allowed = remote.activityAccess {
                        access("View Activity", on: allowed, id: "activityAccess")
                        hint("Shares task titles, projects, workers, changes and results, not transcripts or logs.")
                        answerAccess
                        access("Direct work", on: remote.direct, id: "directAccess")
                        hint("Allows replies, follow-ups, dismissals and stopping supported tasks. Review plans needs both permissions.")
                    } else {
                        hint("Update Haste on your Mac to use Activity.")
                    }
                    access("App control", on: remote.apps, id: "appsAccess")
                    access("Dictation", on: remote.dictation, id: "dictationAccess")
                    access("Desktop intelligence", on: remote.intelligence, id: "intelligenceAccess")
                    if let allowed = remote.profileAccess {
                        access("Profile", on: allowed, id: "profileAccess")
                    }
                    access("Background tabs in Brave", on: remote.braveTabs == .ready, id: "braveTabsStatus")
                    if remote.braveTabs != .ready {
                        hint(remote.braveTabs.help).accessibilityIdentifier("braveTabsHelp")
                    }
                }
                .padding(.top, 14)
            }
            .accessibilityIdentifier("advancedAccess")
        }
        if remote.paired {
            PrivateRouteSettings()
            forgetButton
        }
    }

    @ViewBuilder private var answerAccess: some View {
        if let allowed = remote.agentAnswers {
            access("Agent answers", on: allowed, id: "agentAnswers")
            hint("Shows the final answer when you open a finished turn. Answers aren’t saved in History.")
        }
    }

    @ViewBuilder private var pcAccess: some View {
        if let allowed = remote.activityAccess {
            access("View Activity", on: allowed, id: "activityAccess")
            hint("Shares task titles, projects, workers, progress and results. File names are optional. Transcripts and logs stay on your PC.")
            answerAccess
            access("Direct work", on: remote.direct, id: "directAccess")
            hint("Send follow-ups to Compi, stop Haste tasks and dismiss or clear results. Approvals and decisions stay on your PC.")
        } else {
            hint(remote.activityHelp)
        }
        Divider()
        access("System uptime", on: remote.pcControls.uptime, id: "uptimeAccess")
        access("System readings", on: remote.pcControls.systemInfo, id: "systemInfoAccess")
        access("Media and volume", on: remote.pcControls.media, id: "mediaAccess")
        hint("Change permissions in Haste → Settings → Devices → iPhone access on your PC.")
    }

    @ViewBuilder private var hostConnection: some View {
        HStack(spacing: 12) {
            Image(systemName: remote.hostSymbol).font(.title2).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(remote.paired ? remote.hostName : "No computer paired").font(.headline)
                let status = remote.connected ? "Connected" : remote.paired ? "Disconnected" : "Not paired"
                hint(remote.isPC ? "Windows PC · \(status)" : status)
            }
            Spacer(minLength: 0)
            if remote.paired && !remote.connected {
                Button("Reconnect") { remote.reconnect() }
                    .foregroundStyle(Color.lilac)
                    .frame(minHeight: 44)
            }
        }
        if !remote.paired {
            hint("Open Haste → Settings → Devices on your Mac or PC. Turn on sharing and choose Pair iPhone.")
        } else if !remote.connected {
            hint(Remote.sharingHelp)
        }
    }

    @ViewBuilder private var privacy: some View {
        if scenePhase == .active {
            LabeledContent("Microphone") {
                switch AVAudioApplication.shared.recordPermission {
                case .granted: Text("Allowed")
                case .denied: Text("Denied")
                default: Text("Not requested")
                }
            }
            #if !(targetEnvironment(simulator) && canImport(HasteVoice))
            LabeledContent("Speech recognition") {
                switch SFSpeechRecognizer.authorizationStatus() {
                case .authorized: Text("Allowed")
                case .denied: Text("Denied")
                case .restricted: Text("Restricted")
                default: Text("Not requested")
                }
            }
            #endif
        }
        hint("Haste asks for voice access when you use the microphone. Audio stays on this iPhone. Your \(remote.hostKind) receives the text you send.")
        hint("Allow Local Network to find your \(remote.hostKind) over Wi-Fi.")
        Button("Open iPhone Settings", systemImage: "arrow.up.right.square") {
            if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
        }
        .foregroundStyle(Color.lilac)
        .frame(minHeight: 44)
        Divider()
        Text("Device permissions").font(.headline)
        hint("Your \(remote.hostKind) decides what this iPhone can see and control. Change access in Haste → Settings → Devices on your \(remote.hostKind).")
        devicesLink
    }

    private var devicesLink: some View {
        Button("View devices", systemImage: "laptopcomputer.and.iphone") { category = .devices }
            .foregroundStyle(Color.lilac)
            .frame(minHeight: 44)
            .accessibilityIdentifier("viewDevices")
    }

    private func access(_ title: String, on: Bool, id: String) -> some View {
        LabeledContent(title) {
            Text(on ? "On" : "Off")
                .foregroundStyle(on ? Color.mint : Color.porcelain.opacity(0.7))
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(title)
        .accessibilityValue(on ? "On" : "Off")
        .accessibilityIdentifier(id)
    }

    private func hint(_ text: String) -> some View {
        Text(text)
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var forgetButton: some View {
        Button(role: .destructive) {
            confirmingForget = true
        } label: {
            Label("Forget \(remote.hostKind)", systemImage: "trash")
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
        .confirmationDialog("Forget \(remote.hostName)?", isPresented: $confirmingForget,
                            titleVisibility: .visible) {
            Button("Forget \(remote.hostKind)", role: .destructive) {
                dismiss()
                remote.forget()
            }
        } message: {
            Text(remote.connected ? "You’ll need to pair again to use this \(remote.hostKind)." :
                 "Also remove this iPhone in Haste → Settings → Devices on your \(remote.hostKind).")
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
