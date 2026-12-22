import SwiftUI

struct Home: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.accessibilityReduceMotion) private var reduced
    @AppStorage("reviewBeforeSending") private var reviewBeforeSending = false
    @State private var dismissedResult = false
    @StateObject private var speech = Speech()
    @State private var section = RemoteSection.remote
    @State private var draft: PhoneRequest?
    @State private var recording: (dictation: Bool, field: UUID?)?
    @State private var selection: TextSelection?
    @State private var visibleSection: String?
    @FocusState private var editing: Bool

    private var reviewing: Bool { draft != nil }
    private var capturing: Bool { speech.listening || speech.finalizing }
    private var automatic: Bool {
        !reviewBeforeSending && !reviewing && remote.connected && !remote.busy && scenePhase == .active
    }

    var body: some View {
        GeometryReader { proxy in
            let wide = proxy.size.width >= 720
            if remote.paired {
                workspace(wide: wide, compact: proxy.size.height < 440)
            } else {
                Pairing(wide: wide, height: proxy.size.height, reviewBeforeSending: $reviewBeforeSending)
            }
        }
        .background {
            ZStack {
                Color.obsidian
                RadialGradient(colors: [.mercury.opacity(0.12), .clear],
                               center: UnitPoint(x: 0.64, y: 0.43), startRadius: 0, endRadius: 380)
                LinearGradient(colors: [.indigo.opacity(0.08), .clear, .black.opacity(0.22)],
                               startPoint: .topLeading, endPoint: .bottomTrailing)
            }
            .ignoresSafeArea()
        }
        .preferredColorScheme(.dark)
        .foregroundStyle(Color.porcelain)
        .tint(.porcelain)
        .sensoryFeedback(.selection, trigger: section)
        .sensoryFeedback(trigger: remote.status) { old, new in
            guard old == "pending" else { return nil }
            switch new {
            case "verified", "reply", "answer", "discover": return .success
            case "blocked": return .warning
            default: return nil
            }
        }
        .onChange(of: remote.paired) { _, paired in
            if !paired {
                speech.cancel()
                clearDraft()
                section = .remote
                visibleSection = nil
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background && capturing { speech.cancel() }
            if phase == .inactive { speech.interrupt() }
        }
        .onDisappear {
            speech.cancel()
            remote.discardPreparation()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            speech.interrupt()
            remote.discardPreparation()
        }
        // Observe every change, even if disconnection and reauthorization occur
        // between two SwiftUI frames. Never promote an in-progress recording.
        .onReceive(remote.$connected) { if !$0 { speech.requireReview() } }
        .onReceive(remote.$busy) { if $0 { speech.requireReview() } }
        .onReceive(speech.completed) { recognition in
            defer { recording = nil }
            guard let recognition, remote.paired, scenePhase == .active,
                  UIApplication.shared.applicationState == .active else {
                if recording != nil { remote.discardPreparation() }
                return
            }
            let request: PhoneRequest
            if let recording {
                request = PhoneRequest(recognition.text, source: .voice(dictation: recording.dictation),
                                       captured: recording.field)
            } else if let draft {
                request = draft.edited(appending(recognition.text))
            } else {
                return
            }
            // A late field check can enable Send, never send on its own.
            if recognition.send && automatic && submit(request) { return }
            draft = request
        }
        .onChange(of: dismissedResult) { _, dismissed in
            if dismissed { remote.stopReading() }
        }
        .onChange(of: editing) { _, focused in
            if focused { visibleSection = "mic" }
        }
        .onChange(of: speech.error) { _, error in
            if error != nil { visibleSection = "speechError" }
        }
        .onChange(of: remote.notice) { _, notice in
            if notice != nil { visibleSection = "notice" }
        }
    }

    // Insert the sidebar alongside the same detail hierarchy. Folding must not re-create
    // the focused field, its selection, the recording gesture or the scroll view.
    private func workspace(wide: Bool, compact: Bool) -> some View {
        HStack(spacing: 0) {
            if wide {
                ComputerSidebar(section: $section)
                    .frame(width: 224)
                    .padding(.leading, 12).padding(.vertical, 10)
                    .disabled(reviewing || capturing)
            }
            VStack(spacing: 0) {
                DeviceHeader(reviewBeforeSending: $reviewBeforeSending) {
                    if wide && section != .remote {
                        Button("Remote", systemImage: "waveform") { section = .remote }
                            .accessibilityIdentifier("returnToRemote")
                    }
                }
                .padding(.horizontal, wide ? 24 : 18)
                .padding(.vertical, compact ? 4 : 10)
                .disabled(capturing)

                if section == .remote {
                    voice(wide: wide, compact: compact)
                } else {
                    ComputerPanel(wide: wide, section: $section, runCommand: runCommand)
                }

                if capturing {
                    Button("Cancel", systemImage: "xmark") { speech.cancel() }
                        .buttonStyle(.glass).controlSize(.large)
                        .accessibilityIdentifier("cancel")
                        .frame(minHeight: wide ? 68 : 76)
                } else if let draft {
                    composer(for: draft, compact: compact)
                } else if section == .remote && wide {
                    shortcutDock(wide: true)
                } else if !wide {
                    compactNavigation
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var showOutcome: Bool {
        remote.request != nil && !dismissedResult && !reviewing && !capturing
    }

    private func voice(wide: Bool, compact: Bool) -> some View {
        GeometryReader { proxy in
            let height = proxy.size.height
            let width = max(0, min(proxy.size.width - 36, wide ? 450 : 380))
            ScrollView {
                VStack(spacing: 0) {
                    if let notice = remote.notice { Notice(message: notice).id("notice") }
                    if let error = speech.error {
                        Notice(message: error, identifier: "speechError").id("speechError")
                    }
                    if !reviewing && !compact && !showOutcome {
                        ComputerOverview(wide: wide, section: $section)
                            .opacity(capturing ? 0 : 1)
                            .disabled(capturing)
                    }
                    Spacer(minLength: 10)
                    // Reserve room for partial words without displacing the
                    // recording gesture on the shorter Duo cover display.
                    if !showOutcome && (!reviewing || capturing) {
                        Color.clear
                            .frame(height: compact ? 44 : height < 500 ? 64 : wide ? 72 : 100)
                            .overlay(alignment: .bottom) {
                                if capturing {
                                    Text(appending(speech.transcript))
                                        .font(.title3.weight(.medium))
                                        .lineLimit(compact ? 1 : height < 500 || wide ? 2 : 3)
                                        .truncationMode(.head)
                                        .privacySensitive().accessibilityIdentifier("transcript")
                                        .padding(.bottom, compact ? 4 : 16)
                                } else if remote.connected {
                                    Button("What can you do?", systemImage: "sparkles") { runCommand("What can you do?") }
                                        .buttonStyle(.plain).foregroundStyle(Color.mercury)
                                        .font(.subheadline.weight(.medium))
                                        .frame(minHeight: 44)
                                        .disabled(remote.busy)
                                        .accessibilityHint("Show commands available on your Mac")
                                        .accessibilityIdentifier("shortcut-discover")
                                }
                            }
                    }
                    VoicePill(speech: speech, status: showOutcome ? (remote.webReply ? "verified" : remote.status) : nil,
                              width: width, compact: compact || showOutcome, sendOnStop: automatic,
                              dictation: remote.dictation, unavailable: micUnavailable, prepare: prepareCapture)
                        .disabled(!capturing && (remote.busy || micUnavailable != nil))
                        .id("mic").zIndex(1)
                    if let draft, draft.requiresField(remote.preparation) {
                        dictationHint(for: draft)
                            .padding(.top, 10).frame(maxWidth: 346)
                    } else if !capturing && !showOutcome && remote.dictation {
                        Text(reviewing ? "Send runs this request on your Mac."
                             : "Speak to type in a Mac text field. Say “Haste” first for a command or question.")
                            .font(.footnote).foregroundStyle(.secondary).padding(.top, 10)
                    }
                    if showOutcome, let request = remote.request {
                        LatestOutcome(request: request, wide: wide, readingHeight: max(144, height - 282),
                                      runCommand: runCommand, edit: { compose(request) }, dismiss: { dismissedResult = true })
                            .frame(maxWidth: wide ? 576 : 430)
                            .id("request")
                            .transition(reduced ? .identity : .asymmetric(
                                insertion: .scale(scale: 0.95, anchor: .top).combined(with: .offset(y: -10)).combined(with: .opacity),
                                removal: .opacity))
                    }
                    Spacer(minLength: 10)
                    if !wide && !reviewing && !showOutcome && (remote.expanded || remote.canOpenBraveTab) {
                        shortcutDock(wide: false)
                            .opacity(capturing ? 0 : 1)
                            .disabled(capturing)
                    }
                }
                .animation(reduced ? nil : .smooth(duration: 0.32), value: showOutcome)
                .scrollTargetLayout()
                .multilineTextAlignment(.center)
                .padding(.horizontal, 16).padding(.vertical, 8)
                .frame(maxWidth: 610, minHeight: height)
                .frame(maxWidth: .infinity)
            }
            .scrollPosition(id: $visibleSection)
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)
        }
    }

    private var micUnavailable: String? {
        draft?.requiresField(remote.preparation) == true ? "Review dictation" : nil
    }

    private func prepareCapture() -> Bool {
        guard scenePhase == .active, UIApplication.shared.applicationState == .active,
              !remote.busy, micUnavailable == nil else { return false }
        editing = false
        selection = nil
        remote.stopReading()
        // Appending to an existing request keeps its original routing context.
        if let draft, draft.source != .typed || !draft.text.isEmpty { return true }
        recording = (!remote.connected || remote.dictation, remote.prepareDictation())
        return true
    }

    private func dictationHint(for request: PhoneRequest) -> some View {
        Group {
            if request.intent == .dictation && request.text.isEmpty {
                Text("Add the words you want to insert after “Dictate”.")
            } else {
                let automatic = request.intent == .automatic
                switch remote.preparation?.id == request.captured ? remote.preparation : nil {
                case .waiting:
                    Label("Checking the text field on your Mac…", systemImage: "clock")
                case .ready:
                    Label(automatic ? "Send inserts text in the selected Mac field. Start with “Haste” for a command."
                          : "Keep the same text field selected on your Mac.", systemImage: "checkmark.circle")
                case .noField(_, let message), .failed(_, let message):
                    Label(automatic ? "\(message) Start with “Haste” for a command." : message,
                          systemImage: "exclamationmark.circle").foregroundStyle(.orange)
                case nil:
                    if automatic {
                        Text("No Mac field confirmed. Cancel and start again, or start with “Haste” for a command.")
                    } else if !remote.connected {
                        Text("Reconnect to dictate into a text field on your Mac.")
                    } else if !remote.dictation {
                        Text("Turn on Dictation for this iPhone in Haste → Settings → iPhone on your Mac.")
                    } else {
                        Text("The Mac field was released. Copy your words before cancelling, then start again.")
                    }
                }
            }
        }
        .font(.footnote).foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityIdentifier("dictationHint")
    }

    private func shortcutDock(wide: Bool) -> some View {
        GlassEffectContainer(spacing: 6) {
            HStack(spacing: 10) {
                Shortcuts(wide: wide, runCommand: runCommand)
                if wide {
                    keyboard.buttonBorderShape(.circle).labelStyle(.iconOnly)
                }
            }
            .font(.subheadline.weight(.medium))
            .buttonStyle(.glass).controlSize(.large)
        }
        .frame(minHeight: wide ? 68 : 52)
    }

    private func appending(_ text: String) -> String {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty else { return draft?.original ?? "" }
        guard let draft = draft?.original, !draft.isEmpty else { return words }
        return draft + (draft.last?.isWhitespace == false ? " " : "") + words
    }

    private var compactNavigation: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 12) {
                HStack(spacing: 0) {
                    ForEach(RemoteSection.allCases) { item in
                        let selected = section == item
                        Button { section = item } label: {
                            VStack(spacing: 3) {
                                Image(systemName: item.symbol).font(.system(size: 18, weight: .medium))
                                if !typeSize.isAccessibilitySize {
                                    Text(item.title).font(.caption2.weight(.medium)).lineLimit(1).minimumScaleFactor(0.7)
                                }
                            }
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(Color.mercury.opacity(selected ? 0.2 : 0), in: .capsule)
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Color.porcelain.opacity(selected ? 1 : 0.63))
                        .accessibilityLabel(item.title)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("section-\(item.rawValue)")
                    }
                }
                .padding(4)
                .glassEffect(.regular, in: .capsule)
                if section == .remote {
                    keyboard
                        .labelStyle(.iconOnly).font(.title3)
                        .buttonStyle(.glass).buttonBorderShape(.circle).controlSize(.extraLarge)
                }
            }
        }
        .frame(maxWidth: 470)
        .padding(.horizontal, 14).padding(.vertical, 8)
    }

    private var keyboard: some View {
        Button("Type a request", systemImage: "keyboard") { compose("") }
            .accessibilityIdentifier("keyboard")
    }

    private func compose(_ text: String) {
        guard !capturing, !reviewing else { return }
        selection = nil
        editDraft(text)
    }

    private func editDraft(_ text: String) {
        var request = draft?.edited(text) ?? PhoneRequest(text)
        // Only a typed draft can acquire a field while editing.
        if request.source == .typed && (request.intent == .dictation) != (draft?.intent == .dictation) {
            if request.intent == .dictation {
                request.captured = remote.prepareDictation()
            } else {
                request.captured = nil
                remote.discardPreparation()
            }
        }
        draft = request
    }

    private func runCommand(_ command: String) {
        guard !capturing, !reviewing else { return }
        submit(PhoneRequest(command, source: .shortcut))
    }

    @discardableResult
    private func submit(_ request: PhoneRequest) -> Bool {
        guard !capturing, scenePhase == .active, remote.send(request) else { return false }
        clearDraft()
        section = .remote
        dismissedResult = false
        visibleSection = "mic"
        return true
    }

    private func composer(for request: PhoneRequest, compact: Bool) -> some View {
        GlassEffectContainer(spacing: 6) {
            HStack(alignment: .bottom, spacing: 8) {
                Button("Cancel", systemImage: "xmark", action: clearDraft)
                    .buttonStyle(.glass)
                    .accessibilityIdentifier("cancel")

                TextField("Request", text: Binding(get: { draft?.original ?? "" }, set: { text in
                    // Resigning first responder can flush a final edit after Cancel or Send.
                    guard draft != nil else { return }
                    editDraft(text)
                }), selection: $selection,
                          prompt: Text(request.source == .typed ? "Ask, command, or start with “Dictate”" : "Edit your words"), axis: .vertical)
                    .lineLimit(compact ? 1...2 : 1...5)
                    .fixedSize(horizontal: false, vertical: true)
                    .focused($editing)
                    .padding(.horizontal, 16).padding(.vertical, 12)
                    .frame(minHeight: 48)
                    .glassEffect(.regular, in: .rect(cornerRadius: 24))
                    .privacySensitive()
                    .accessibilityIdentifier("draft")
                    .onAppear { if request.original.isEmpty { editing = true } }

                Button("Send", systemImage: "arrow.up") {
                    if let draft { submit(draft) }
                }
                .foregroundStyle(Color.obsidian)
                .buttonStyle(.glassProminent)
                .disabled(remote.target(for: request) == nil)
                .accessibilityHint(request.requiresField(remote.preparation) ? "Insert this text in the captured Mac field" : "Send this request to the Mac")
                .accessibilityIdentifier("send")
            }
            .controlSize(.large).labelStyle(.iconOnly).buttonBorderShape(.circle)
        }
        .frame(maxWidth: 610)
        .padding(.horizontal, 14).padding(.vertical, compact ? 6 : 12)
    }

    private func clearDraft() {
        editing = false
        selection = nil
        draft = nil
        remote.discardPreparation()
    }
}

extension Color {
    static let mercury = Color(red: 0.61, green: 0.55, blue: 1.0)
    static let obsidian = Color(red: 0.043, green: 0.043, blue: 0.055)
    static let porcelain = Color(red: 0.98, green: 0.973, blue: 0.957)
}
