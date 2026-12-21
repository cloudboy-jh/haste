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
    @State private var draft = ""
    @State private var selection: TextSelection?
    @State private var visibleSection: String?
    @State private var reviewing = false
    @FocusState private var editing: Bool

    private var capturing: Bool { speech.listening || speech.finalizing }
    private var automatic: Bool {
        !reviewBeforeSending && !reviewing && draft.isEmpty && remote.connected && !remote.busy && scenePhase == .active
    }

    var body: some View {
        GeometryReader { proxy in
            let wide = proxy.size.width >= 720
            if remote.paired {
                workspace(wide: wide, compact: proxy.size.height < 440)
            } else {
                Pairing(wide: wide, height: proxy.size.height)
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
        .onDisappear { speech.cancel() }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            speech.interrupt()
        }
        // Observe every change, even if disconnection and reauthorization occur
        // between two SwiftUI frames. Never promote an in-progress recording.
        .onReceive(remote.$connected) { if !$0 { speech.requireReview() } }
        .onReceive(remote.$busy) { if $0 { speech.requireReview() } }
        .onReceive(speech.completed) { recognition in
            guard remote.paired, scenePhase == .active, UIApplication.shared.applicationState == .active else { return }
            if recognition.send && automatic && submit(recognition.text) { return }
            draft = appending(recognition.text)
            reviewing = true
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
                    ComputerPanel(wide: wide, section: $section, compose: compose)
                }

                if capturing {
                    Button("Cancel", systemImage: "xmark") { speech.cancel() }
                        .buttonStyle(.glass).controlSize(.large)
                        .accessibilityIdentifier("cancel")
                        .frame(minHeight: wide ? 68 : 76)
                } else if reviewing {
                    composer(compact: compact)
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
                    Spacer(minLength: 12)
                    // Keep the microphone under the thumb as partial words arrive.
                    // On the cover, the extra space also moves it closer to the dock.
                    if !showOutcome && (!reviewing || capturing) {
                        Color.clear
                            .frame(height: compact ? 44 : wide ? 68 : 104)
                            .overlay(alignment: .bottom) {
                                if capturing {
                                    Text(appending(speech.transcript))
                                        .font(.title3.weight(.medium))
                                        .lineLimit(compact ? 1 : wide ? 2 : 3)
                                        .truncationMode(.head)
                                        .privacySensitive().accessibilityIdentifier("transcript")
                                        .padding(.bottom, compact ? 4 : 16)
                                } else if remote.connected {
                                    Button("What can you do?", systemImage: "sparkles") { compose("What can you do?") }
                                        .buttonStyle(.plain).foregroundStyle(Color.mercury)
                                        .font(.subheadline.weight(.medium))
                                        .frame(minHeight: 44)
                                        .accessibilityHint("Review a Discover request before sending")
                                        .accessibilityIdentifier("shortcut-discover")
                                }
                            }
                    }
                    VoicePill(speech: speech, status: showOutcome ? remote.status : nil, test: false,
                              width: width, compact: compact || showOutcome, sendOnStop: automatic) {
                        editing = false
                        selection = nil
                    }
                    .disabled(remote.busy && !capturing)
                    .id("mic").zIndex(1)
                    if showOutcome, let request = remote.request {
                        LatestOutcome(request: request, wide: wide, readingHeight: max(160, height - 242),
                                      compose: compose, dismiss: { dismissedResult = true })
                            .frame(maxWidth: wide ? 576 : 430)
                            .id("request")
                            .transition(reduced ? .identity : .asymmetric(
                                insertion: .scale(scale: 0.72, anchor: .top).combined(with: .offset(y: -28)).combined(with: .opacity),
                                removal: .opacity))
                    }
                    Spacer(minLength: 12)
                    if !wide && !reviewing && !showOutcome {
                        shortcutDock(wide: false)
                            .opacity(capturing ? 0 : 1)
                            .disabled(capturing)
                    }
                }
                .animation(reduced ? nil : .smooth(duration: 0.46), value: showOutcome)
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

    private func shortcutDock(wide: Bool) -> some View {
        GlassEffectContainer(spacing: 6) {
            HStack(spacing: 10) {
                Shortcuts(wide: wide, compose: compose)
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
        guard !words.isEmpty else { return draft }
        guard !draft.isEmpty else { return words }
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

    private func compose(_ command: String) {
        guard !capturing, !reviewing else { return }
        section = .remote
        selection = nil
        draft = command
        reviewing = true
    }

    @discardableResult
    private func submit(_ text: String) -> Bool {
        guard !capturing, scenePhase == .active, remote.send(text) else { return false }
        clearDraft()
        dismissedResult = false
        visibleSection = "mic"
        return true
    }

    private func composer(compact: Bool) -> some View {
        GlassEffectContainer(spacing: 6) {
            HStack(alignment: .bottom, spacing: 8) {
                Button("Cancel", systemImage: "xmark", action: clearDraft)
                    .buttonStyle(.glass)
                    .accessibilityIdentifier("cancel")

                TextField("Request", text: $draft, selection: $selection,
                          prompt: Text("Ask a question or give a command"), axis: .vertical)
                    .lineLimit(compact ? 1...2 : 1...5)
                    .fixedSize(horizontal: false, vertical: true)
                    .focused($editing)
                    .padding(.horizontal, 16).padding(.vertical, 12)
                    .frame(minHeight: 48)
                    .glassEffect(.regular, in: .rect(cornerRadius: 24))
                    .privacySensitive()
                    .accessibilityIdentifier("draft")
                    .onAppear { if draft.isEmpty { editing = true } }

                Button("Send", systemImage: "arrow.up") {
                    submit(draft.trimmingCharacters(in: .whitespacesAndNewlines))
                }
                .foregroundStyle(Color.obsidian)
                .buttonStyle(.glassProminent)
                .disabled(!remote.connected || remote.busy || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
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
        draft = ""
        reviewing = false
    }
}

extension Color {
    static let mercury = Color(red: 0.61, green: 0.55, blue: 1.0)
    static let obsidian = Color(red: 0.043, green: 0.043, blue: 0.055)
    static let porcelain = Color(red: 0.98, green: 0.973, blue: 0.957)
}
