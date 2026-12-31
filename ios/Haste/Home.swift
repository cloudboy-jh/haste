import Combine
import SwiftUI

struct Home: View {
    @EnvironmentObject private var fleet: MachineFleet
    @EnvironmentObject private var remote: Remote
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduced
    @AppStorage("reviewBeforeSending") private var reviewBeforeSending = false
    @AppStorage("showLiveWords") private var showLiveWords = true
    @AppStorage("hapticsEnabled") private var hapticsEnabled = true
    @AppStorage("activityAlerts") private var activityAlerts = true
    #if HASTE_PUSH
    @EnvironmentObject private var push: ActivityPush
    #endif
    @State private var dismissedResult = false
    @State private var drawerBounds = CGRect.zero
    @State private var showingProfile = false
    @State private var showingSettings = false
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @AppStorage("dockPlacement") private var placement = DockPlacement.automatic
    @State private var remoteOpen = false
    @State private var query = ActivityQuery()
    @State private var listPosition: MachineTask.ID?
    @StateObject private var speech = Speech()
    @StateObject private var liveActivity = LiveActivityController()
    @State private var hasHinge = false
    @State private var section = MachinePage.overview
    @State private var expandedSessions: Set<String> = []
    @State private var destination = Destination.home
    @State private var selectedWork: WorkRef?
    @State private var sidebarHidden = false
    @State private var historyPairing: UUID?
    @State private var followUp: WorkDraft?
    @State private var draft: PhoneRequest?
    @State private var editingDictation = false
    @State private var recording: VoiceRecording?
    @State private var selection: TextSelection?
    @State private var visibleSection: String?
    @FocusState private var editing: Bool

    private var owner: Remote? { selectedWork.flatMap { fleet.owner(of: $0) } }
    private var showingReview: Bool { destination == .home && selectedWork != nil }
    private var canOpenReview: Bool {
        !locked && recording == nil && !showingProfile && !showingSettings && fleet.adding == nil &&
            scenePhase == .active && UIApplication.shared.isProtectedDataAvailable
    }
    private var alertSource: Remote? {
        fleet.machines.first { $0.workAlert?.needsAttention == true } ?? fleet.machines.first { $0.workAlert != nil }
    }
    private var deliveryNotice: String? {
        #if HASTE_PUSH
        if let notice = push.notice { return notice }
        #endif
        return fleet.reviewRouter.notice
    }
    private var reviewing: Bool { draft != nil }
    private var capturing: Bool { speech.listening || speech.finalizing }
    private var locked: Bool { reviewing || capturing || followUp != nil }
    private var automatic: Bool {
        !reviewBeforeSending && !reviewing && remote.connected && !remote.busy && scenePhase == .active
    }

    private var wide: Bool { horizontalSizeClass == .regular }
    private let activityColumn: CGFloat = 304
    private var splitActivity: Bool {
        wide && destination == .activity && selectedWork != nil && !sidebarHidden
    }
    private var fullRemote: Bool { destination == .machines && section == .overview && selectedWork == nil && !capturing }
    private var usingRemote: Bool { remoteOpen || fullRemote }
    private var speakerDrawerOpen: Bool { remote.showingSpeakers && !usingRemote }
    private var showDock: Bool { !locked }

    private var layout: some View {
        GeometryReader { proxy in
            if remote.paired {
                // Duo reserves a column for the clock. Only use it below the
                // status controls; the header and scrollable lists stay inset.
                let rail = hasHinge ? proxy.safeAreaInsets.trailing : 0
                let side = placement == .side || (placement == .automatic && hasHinge)
                let showRail = side && (showDock || (wide && followUp != nil && !editing && !capturing))
                let inset = showRail ? max(rail, wide ? 76 : 67) : rail
                let compact = proxy.size.height < 440
                let inline = wide && !side && proxy.size.width >= 680
                VStack(spacing: 0) {
                    workspace(wide: wide, compact: compact, homeLeadingInset: side ? 0 : rail)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .padding(.trailing, inset)
                        .contentShape(.rect)
                        .simultaneousGesture(SpatialTapGesture(coordinateSpace: .global).onEnded { tap in
                            if !drawerBounds.contains(tap.location) { remote.closeSpeakers() }
                        }, isEnabled: speakerDrawerOpen)
                        .blur(radius: remoteOpen && !reduced ? 2 : 0)
                        // Hide the full page, including nested playback controls, behind the remote.
                        .accessibilityElement(children: remoteOpen ? .ignore : .contain)
                        .accessibilityHidden(remoteOpen)
                        .allowsHitTesting(!remoteOpen)
                        .overlay {
                            if remoteOpen {
                                DockRemote(side: side, openMachines: { show(.machines) }, openApps: { show(.machines, control: .inventory(.apps)) },
                                           typeRequest: typeRequest, runCommand: runCommand, dismiss: { remoteOpen = false })
                                    .padding(.trailing, inset)
                                    .transition(reduced ? .opacity : .opacity.combined(with: .offset(x: side ? 22 : 0, y: side ? 0 : 22)))
                            }
                        }
                    // Keep receipts and voice outside the scrolling task.
                    if destination != .home && !remoteOpen {
                        VStack(spacing: 6) {
                            workReceipt
                            if let error = speech.error { Notice(message: error, identifier: "speechError") }
                        }
                        .padding(.horizontal, 12)
                        .padding(.trailing, inset)
                    }
                    HStack(spacing: 20) {
                        if showDock && inline { navigation(side: false) }
                        if destination != .home && (!remoteOpen || inline) && !taskReply && showActivityDock {
                            activityDock(compact: compact)
                                .opacity(remoteOpen ? 0.35 : 1)
                                .accessibilityHidden(remoteOpen)
                                .allowsHitTesting(!remoteOpen)
                                .overlay {
                                    if remoteOpen { Color.clear.contentShape(.rect).onTapGesture { remoteOpen = false } }
                                }
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.trailing, side ? inset : 0)
                    .padding(.top, destination != .home && !taskReply && !compact ? 8 : 0)
                    if showDock && !side && !inline {
                        navigation(side: false).padding(.horizontal, 17)
                    }
                }
                .padding(.bottom, showDock && !side ? 6 : 0)
                .overlay(alignment: .bottomTrailing) {
                    if showRail {
                        navigation(side: true)
                            .disabled(locked)
                            .padding(.trailing, (inset - 54) / 2)
                            .padding(.bottom, compact ? 0 : 12)
                    }
                }
                .padding(.trailing, -rail)
                .background(backdrop)
                .animation(reduced ? nil : .smooth(duration: 0.26), value: remoteOpen)
                .onChange(of: destination) { _, page in
                    if page == .activity, let selectedWork, let owner {
                        listPosition = MachineTask.ID(pairing: owner.pairingID, task: selectedWork.id)
                    } else {
                        listPosition = nil
                    }
                    query = ActivityQuery()
                    expandedSessions.removeAll()
                }
                .onChange(of: remote.feed?.machine) { _, _ in expandedSessions.removeAll() }
                .onChange(of: usingRemote) { _, open in
                    if !open { remote.closeSpeakers() }
                }
                .onChange(of: usingRemote && remote.connected && remote.expanded && !remote.busy && scenePhase == .active, initial: true) { _, ready in
                    if ready { remote.openSpeakers() }
                }
                #if DEBUG
                .onAppear {
                    if ProcessInfo.processInfo.arguments.contains("-preview-settings") { showingSettings = true }
                }
                #endif
            } else {
                Pairing(wide: wide, height: proxy.size.height, reviewBeforeSending: $reviewBeforeSending)
                    .background(backdrop)
            }
        }
        .background(Color.obsidian.ignoresSafeArea())
        .foregroundStyle(Color.porcelain)
        .tint(.porcelain)
    }

    private var backdrop: some View { Color.obsidian.ignoresSafeArea() }

    var body: some View {
        layout
        .overlay { if scenePhase != .active { Color.obsidian.ignoresSafeArea() } }
        .accessibilityHidden(scenePhase != .active)
        .sheet(isPresented: $showingProfile) {
            NavigationStack {
                ProfileView()
                    .toolbar {
                        Button("Done") { showingProfile = false }
                            .accessibilityIdentifier("doneProfile")
                    }
            }
            .presentationSizing(.page)
        }
        .sheet(isPresented: $showingSettings) {
            VoiceSettings(reviewBeforeSending: $reviewBeforeSending).machinePush(remote)
        }
        .sheet(isPresented: Binding(get: { fleet.adding != nil }, set: { if !$0 { fleet.cancelPairing() } })) {
            if let adding = fleet.adding {
                NavigationStack {
                    GeometryReader { proxy in
                        Pairing(wide: proxy.size.width > 660, height: proxy.size.height, reviewBeforeSending: $reviewBeforeSending)
                            .environmentObject(adding)
                            .background(Color.obsidian)
                    }
                    .toolbar { Button("Close") { fleet.cancelPairing() } }
                }
            }
        }
        .sheet(isPresented: Binding(get: { showingReview }, set: { if !$0 && showingReview && !locked { selectedWork = nil } })) {
            VStack(spacing: 0) {
                if let selectedWork, let owner {
                    taskReview(selectedWork, on: owner, compact: true, home: true)
                    workReceipt
                    if let error = speech.error { Notice(message: error, identifier: "speechError") }
                }
            }
            .padding(.top, 12)
            .background(Color.obsidian)
            .foregroundStyle(Color.porcelain)
            .presentationDetents([.fraction(0.7), .large])
            .presentationDragIndicator(.visible)
            .interactiveDismissDisabled(locked)
            .overlay { if scenePhase != .active { Color.obsidian.ignoresSafeArea() } }
        }
        .sensoryFeedback(.selection, trigger: destination) { _, _ in hapticsEnabled }
        .sensoryFeedback(.selection, trigger: section) { _, _ in hapticsEnabled }
        .sensoryFeedback(trigger: remote.status) { old, new in
            guard hapticsEnabled, old == "pending" || old == "approval" else { return nil }
            switch new {
            case "verified", "reply", "answer", "discover": return .success
            case "blocked": return .warning
            default: return nil
            }
        }
        .onChange(of: speakerDrawerOpen) { _, open in
            if open {
                if remote.card?.type == "speakers" { dismissedResult = true }
                visibleSection = "mic"
            }
        }
        .onChange(of: visibleWork, initial: true) { _, ref in
            for mac in fleet.machines { mac.viewingWork = ref?.pairingID == mac.pairingID ? ref : nil }
        }
        .onChange(of: openedDetail, initial: true) { _, ref in
            for machine in fleet.machines {
                machine.reviewAnswer(ref?.pairingID == machine.pairingID ? ref : nil)
            }
        }
        .onChange(of: fleet.machines.compactMap(\.commandReview), initial: true) { _, targets in
            for target in targets {
                guard let mac = fleet.owner(of: target) else { continue }
                mac.finishCommandReview(deferred: !canOpenReview)
                if canOpenReview { review(target) }
            }
        }
        // Stay below the header and the closed Duo's top-edge gesture area.
        .overlay(alignment: .top) { workAlert.padding(.top, 64) }
        #if HASTE_PUSH
        .onChange(of: push.review, initial: true) { _, _ in reviewNotification() }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)
            .merge(with: NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification))) { _ in
            push.checkTap()
            reviewNotification()
        }
        #endif
        .overlay(alignment: .top) {
            if scenePhase == .active, let notice = deliveryNotice {
                Button {
                    #if HASTE_PUSH
                    if push.notice != nil { push.notice = nil; return }
                    #endif
                    fleet.reviewRouter.notice = nil
                } label: {
                    HStack {
                        Text(notice).font(.subheadline.weight(.medium)).multilineTextAlignment(.leading)
                        Image(systemName: "xmark.circle.fill")
                    }
                    .padding(14).background(.regularMaterial, in: .rect(cornerRadius: 18))
                }
                .buttonStyle(.plain).padding(.horizontal).padding(.top, 64)
                .accessibilityHint("Dismiss")
                .accessibilityIdentifier("pushNotice")
            }
        }
        .task(id: alertSource?.workAlert) {
            guard let source = alertSource, let alert = source.workAlert else { return }
            do { try await Task.sleep(for: .seconds(4)) } catch { return }
            if source.workAlert == alert { source.dismissWorkAlert() }
        }
        .onChange(of: remote.pairingID) { _, _ in
            speech.cancel()
            liveActivity.endNow()
            dismissedResult = !remote.commandBusy
            section = .overview
            expandedSessions.removeAll()
            visibleSection = nil
            if !locked { show(.home) }
        }
        .onChange(of: fleet.machines.map(\.pairingID)) { _, _ in
            if selectedWork != nil && owner == nil {
                speech.cancel()
                followUp = nil
                selectedWork = nil
            }
        }
        .onChange(of: remote.paired) { _, paired in
            if !paired {
                speech.cancel()
                showingProfile = false
                showingSettings = false
                remoteOpen = false
                destination = .home
                selectedWork = nil
                followUp = nil
                clearDraft()
                section = .overview
                visibleSection = nil
            }
        }
        .onChange(of: scenePhase, initial: true) { _, phase in
            if phase != .active { speech.interrupt() }
            if phase == .background, followUp != nil, capturing { speech.cancel() }
            fleet.setActive(phase == .active, preservingRecording: speech.canContinue)
            if phase == .active {
                liveActivity.releaseBackgroundTime()
                #if HASTE_PUSH
                reviewNotification()
                #endif
            } else if phase == .background {
                if speech.finalizing || fleet.machines.contains(where: \.commandBusy) || liveActivity.displayingResult || showingDemo {
                    continueRequest()
                } else if !speech.canContinue {
                    fleet.enteredBackground()
                }
            }
        }
        .onDisappear {
            speech.cancel()
            liveActivity.endNow()
            remote.discardPreparation()
            owner?.reviewAnswer(nil)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            speech.interrupt()
        }
        // Observe every change, even if disconnection and reauthorization occur
        // between two SwiftUI frames. Never promote an in-progress recording.
        .onReceive(remote.$connected) { if !$0 { speech.requireReview() } }
        .onReceive(remote.$commandBusy) { if $0 { speech.requireReview() } }
        .onReceive(speech.$transcript.combineLatest(remote.$preparation)) { words, preparation in
            guard let recording, speech.listening else { return }
            liveActivity.setCommand(recording.mode(for: words, preparation: preparation) == .command)
        }
        .onReceive(speech.completed) { recognition in
            defer { recording = nil }
            // Targeted speech is never interpreted as a PhoneRequest. Even a
            // final arriving after the source disappears only edits this draft.
            if followUp != nil {
                if let recognition, remote.paired { followUp?.append(recognition.text) }
                return
            }
            guard let recognition, remote.paired else {
                if recording != nil { remote.discardPreparation() }
                liveActivity.completed(error: speech.error != nil)
                return
            }
            guard let recording else { return }
            let request = recording.request(recognition.text)
            // A late field check can enable Send, never send on its own.
            if recognition.send && !reviewBeforeSending && !reviewing && submit(request, finishingRecording: true) { return }
            show(.home)
            // “Dictate” spoken during a task cannot acquire a field implicitly
            // or turn into a command when the user edits the unsent words.
            draft = request.intent == .dictation
                ? PhoneRequest(String(request.text), source: .voice(.dictation), captured: request.captured)
                : request
            liveActivity.endNow()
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
        // SwiftUI may not draw another frame in the background. Consume the
        // recorder and request events directly, including Stop from WidgetKit.
        .onReceive(speech.$level) { _ in
            if speech.listening { liveActivity.meter(speech.bands) }
        }
        .onReceive(speech.$finalizing) { finishing in
            guard finishing, followUp == nil else { return }
            if UIApplication.shared.applicationState != .active { continueRequest() }
            liveActivity.finishing()
        }
        .onHingeChange(isEnabled: !hasHinge) { _, context in
            if context.hinge != nil { hasHinge = true }
        }
        .onReceive(remote.$status.dropFirst()) { status in
            if !capturing {
                liveActivity.received(status, animateRunning: !hasHinge, decision: remote.decision, review: remote.commandReviewKey)
            }
        }
        .onChange(of: remote.commandReviewKey) { _, key in
            if !capturing, remote.feed != nil, remote.commandBusy || liveActivity.displayingResult {
                liveActivity.received(remote.status, animateRunning: !hasHinge, decision: remote.decision, review: key)
            }
        }
        .onChange(of: remote.decision?.key) { _, _ in
            if !capturing, remote.feed != nil, remote.commandBusy {
                liveActivity.received(remote.status, animateRunning: !hasHinge, decision: remote.decision, review: remote.commandReviewKey)
            }
        }
    }

    #if HASTE_PUSH
    private func reviewNotification() {
        guard let ref = push.review, scenePhase == .active, UIApplication.shared.isProtectedDataAvailable,
              UIApplication.shared.applicationState == .active else { return }
        let opening = push.opening(ref)
        if let problem = opening.problem {
            push.finishTap(problem)
            return
        }
        guard canOpenReview else {
            push.finishTap("Finish your current review first. Check Activity for the update.")
            return
        }
        push.finishReview(ref)
        openReview(ref, compose: opening == .draft)
    }
    #endif

    @ViewBuilder private var workAlert: some View {
        if let remote = alertSource, let alert = remote.workAlert, activityAlerts, canOpenReview, !remoteOpen,
           UIApplication.shared.isProtectedDataAvailable, let item = remote.feed?.item(alert.ref),
           item.revision == alert.ref.revision, item.state == alert.state, visibleWork != alert.ref {
            HStack(spacing: 12) {
                Button {
                    openAlert(alert, from: remote, followUp: false)
                } label: {
                    HStack(spacing: 8) {
                        WorkState(state: alert.state).labelStyle(.iconOnly).accessibilityHidden(true)
                        Text(alert.summary).font(.headline).multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                        Text("Review").foregroundStyle(Color.lilac)
                    }
                    .frame(minHeight: 44).contentShape(.rect)
                }
                .accessibilityIdentifier("workAlert")
                if item.operation == .followUp && remote.canRespond(alert.ref) {
                    Button("Follow up") { openAlert(alert, from: remote, followUp: true) }
                        .foregroundStyle(Color.lilac).frame(minHeight: 44)
                        .accessibilityIdentifier("alertFollowUp")
                }
            }
            .font(.subheadline.weight(.semibold)).buttonStyle(.plain)
            .padding(.horizontal, 14).padding(.vertical, 7)
            .background(.regularMaterial, in: .rect(cornerRadius: 20))
            .frame(maxWidth: 520).padding(.horizontal, 14).privacySensitive()
        }
    }

    private func openAlert(_ alert: WorkAlert, from source: Remote, followUp: Bool) {
        guard canOpenReview, !remoteOpen, fleet.owner(of: alert.ref) === source else { return }
        let feed = source.feed
        let item = feed?.item(alert.ref)
        let current = item?.state == alert.state && source.workAlert == alert ? item.flatMap { feed?.ref($0) } : nil
        let opening = WorkOpening.resolve(alert.ref, current: current,
                                          viewingAllowed: source.connected && source.activityAccess == true,
                                          followUp: followUp,
                                          canFollowUp: item?.operation == .followUp && source.canRespond(alert.ref))
        if let problem = opening.problem {
            fleet.reviewRouter.notice = problem
            return
        }
        openReview(alert.ref, compose: opening == .draft)
    }

    private func continueRequest() {
        liveActivity.continueBriefly {
            if speech.finalizing || showingDemo { speech.cancel() }
            fleet.enteredBackground()
        }
    }

    private func show(_ page: Destination, work: WorkRef? = nil, control: MachinePage = .overview) {
        remoteOpen = false
        if page != .history { historyPairing = nil }
        destination = page
        selectedWork = work
        section = control
        if !fullRemote { remote.closeSpeakers() }
    }

    private func review(_ ref: WorkRef) {
        openReview(ref, compose: false)
    }

    private func openReview(_ ref: WorkRef, compose: Bool) {
        guard canOpenReview, let source = fleet.owner(of: ref), let item = source.feed?.item(ref),
              item.revision == ref.revision else { return }
        source.dismissWorkAlert()
        query = ActivityQuery()
        show(.activity, work: ref)
        if compose, source.canRespond(ref), item.operation == .followUp {
            followUp = WorkDraft(ref: ref)
        }
    }

    private func startDictation() {
        guard !locked, remote.connected, remote.dictation, !remote.busy else { return }
        show(.home)
        speech.start(prepare: { prepareCapture(.dictation) }, sendOnStop: automatic)
        speech.allowBackground()
    }

    private func newTask() {
        guard !locked else { return }
        show(.home)
        dismissedResult = true
        visibleSection = "mic"
    }

    private func typeRequest() {
        guard !locked else { return }
        show(.home)
        compose("")
        editing = true
    }

    private var tools: some View {
        HStack(spacing: 6) {
            #if DEBUG
            if remote.previewMode {
                PreviewMenu(select: preview, step: previewStep, showStep: showPreviewStep)
            }
            #endif
        }
    }

    @ViewBuilder private var workReceipt: some View {
        let selection = selectedWork ?? visibleWork
        if followUp == nil, let remote = owner ?? fleet.machines.first(where: { $0.receipt(for: selection) != nil }),
           let receipt = remote.receipt(for: selection),
           selectedWork == nil || remote.inlineReceipt(for: selection) == nil {
            HStack {
                Text(fleet.machines.count > 1 ? "\(fleet.displayName(remote)) · \(receipt)" : receipt)
                    .font(.subheadline.weight(.medium)).accessibilityIdentifier("workReceipt")
                if !remote.sendingWork {
                    Button("Dismiss", systemImage: "xmark", action: remote.dismissWorkReceipt)
                        .labelStyle(.iconOnly).frame(width: 44, height: 44)
                }
            }
            .padding(.horizontal, 14).frame(minHeight: 44).background(.thinMaterial, in: .rect(cornerRadius: 18))
        }
    }

    private func navigation(side: Bool) -> some View {
        NavigationDock(side: side, wide: wide, destination: destination, expanded: $remoteOpen,
                       navigate: { show($0) }, newTask: newTask, profile: { showingProfile = true },
                       settings: { showingSettings = true }, dictate: startDictation)
    }

    private var readyToReply: WorkRef? {
        guard let ref = selectedWork, let owner, owner.canRespond(ref),
              owner.feed?.item(ref)?.operation == .followUp else { return nil }
        return ref
    }

    private var taskReply: Bool {
        followUp != nil || (!capturing && readyToReply != nil)
    }

    private var showActivityDock: Bool {
        guard let ref = selectedWork, !capturing, followUp == nil else { return true }
        guard let owner, let item = owner.feed?.item(ref), item.revision == ref.revision else { return false }
        if item.operation == .followUp { return false }
        if item.state == "waiting" { return false }
        return item.source == "Haste" || (item.state == "working" && owner.acceptedReply?.id != ref.id)
    }

    private func activityDock(compact: Bool) -> some View {
        let reply = followUp?.ref ?? (capturing ? nil : readyToReply)
        let name = fleet.displayName(remote)
        let offline = reply == nil && !remote.connected
        let canFollowUp = reply != nil && readyToReply == reply
        return VStack(spacing: 4) {
            if let followUp, scenePhase == .active {
                workComposer(followUp, available: canFollowUp, compact: compact)
            }
            // Keep Mercury in the same view while a hold opens the reply editor.
            HStack(spacing: 8) {
                if followUp != nil {
                    if !capturing { keyboardToggle }
                    Spacer(minLength: 0)
                } else if capturing {
                    Button("Cancel", systemImage: "xmark") { speech.cancel() }
                        .accessibilityIdentifier("cancel")
                } else if let reply {
                    Button {
                        guard readyToReply == reply else { return }
                        followUp = WorkDraft(ref: reply)
                        editing = true
                    } label: {
                        Label("Follow up…", systemImage: "keyboard")
                            .labelStyle(.titleAndIcon).font(.body).foregroundStyle(.secondary)
                            .padding(.leading, 10).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain).accessibilityIdentifier("followUp")
                } else {
                    Button(action: typeRequest) {
                        HStack(spacing: 8) {
                            Image(systemName: "keyboard")
                            Text(offline ? "\(name) · Offline" : name)
                                .font(.subheadline.weight(.medium)).lineLimit(1).truncationMode(.middle)
                                .privacySensitive()
                        }
                        .frame(minHeight: 48).padding(.horizontal, 12)
                        .background(Color.workSurface, in: .capsule)
                        .contentShape(.capsule)
                    }
                    .buttonStyle(.plain).disabled(offline)
                    .accessibilityLabel("Type a request for \(name)")
                    .accessibilityIdentifier("keyboard")
                }
                VoicePill(speech: speech, status: nil, width: capturing ? 200 : reply != nil ? 110 : 120, compact: true,
                          sendOnStop: reply == nil && automatic,
                          mode: recordingMode, showLiveWords: showLiveWords && scenePhase == .active,
                          haptics: hapticsEnabled,
                          unavailable: offline ? "\(name) · Offline" : nil,
                          machineTarget: reply == nil ? name : nil,
                          prepare: { intent in
                              if let reply { return prepareFollowUpCapture(reply) }
                              return prepareCapture(intent)
                          },
                          commandOnly: true, addressed: reply != nil,
                          micDisabled: !capturing && (reply != nil ? !canFollowUp : remote.busy || offline), detailMic: true)
                if let followUp {
                    if !capturing {
                        Button("Send follow-up", systemImage: "arrow.up") {
                            guard !capturing, fleet.owner(of: followUp.ref)?.respond(followUp.ref, action: .followUp, text: followUp.text) == true else { return }
                            closeFollowUp()
                        }
                        .tint(Color.lilac).foregroundStyle(Color.obsidian)
                        .buttonStyle(.glassProminent)
                        .disabled(!canFollowUp || !WorkFeed.validText(followUp.text))
                        .accessibilityIdentifier("sendFollowUp")
                    }
                }
            }
            .buttonStyle(.glass).buttonBorderShape(.circle).controlSize(.large).labelStyle(.iconOnly)
        }
        .modifier(DraftPanel(active: reply != nil, focused: editing))
        .padding(.vertical, locked || !wide ? 8 : 4)
        .padding(.horizontal, reply != nil ? (wide && destination == .activity ? 18 : 9) : 0)
        .frame(maxWidth: reply != nil ? (wide && destination == .activity ? 676 : 658) : nil)
    }

    private func closeFollowUp() {
        editing = false
        selection = nil
        followUp = nil
    }

    private func workComposer(_ draft: WorkDraft, available: Bool, compact: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if !available {
                Text(owner?.connected == false ? "Disconnected. Your draft wasn’t sent." :
                     owner?.activityAccess == false || owner?.direct == false ? "Reply access is off. Your draft wasn’t sent." :
                     "The session changed. Your draft wasn’t sent.")
                    .foregroundStyle(Color.workFailed).font(.subheadline).accessibilityIdentifier("lostTarget")
            }
            HStack(alignment: .top, spacing: 4) {
                if capturing {
                    Text(showLiveWords && !speech.transcript.isEmpty ? speech.transcript : "Recording follow-up…")
                        .font(.body).lineLimit(2).privacySensitive()
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                } else {
                    draftField("Follow-up", prompt: "Follow up…", text: Binding(get: { followUp?.text ?? "" }, set: { text in
                        if followUp?.ref == draft.ref { followUp?.text = text }
                    }), lines: compact ? 1...3 : 1...5)
                    .accessibilityIdentifier("workDraft")
                }
                closeButton(capturing ? "Cancel recording" : "Discard follow-up") {
                    if capturing { speech.cancel() } else { closeFollowUp() }
                }
            }
            if draft.text.utf8.count > 4096 {
                Text("Shorten your reply before sending.").font(.footnote).foregroundStyle(Color.workFailed)
            }
        }
        .padding(.leading, 8)
    }

    private func prepareFollowUpCapture(_ ref: WorkRef) -> Bool {
        guard selectedWork == ref, readyToReply == ref, let owner,
              scenePhase == .active, UIApplication.shared.applicationState == .active else { return false }
        if followUp == nil { followUp = WorkDraft(ref: ref) }
        editing = false
        selection = nil
        owner.stopReading()
        return true
    }

    private func taskReview(_ ref: WorkRef, on source: Remote, compact: Bool, home: Bool) -> some View {
        VStack(spacing: 0) {
            ActivityReview(ref: ref, locked: locked, machines: destination == .machines,
                           openActivity: home ? { show(.activity, work: ref) } : nil,
                           compact: compact, selected: $selectedWork,
                           sidebarHidden: wide && destination == .activity ? $sidebarHidden : nil,
                           history: {
                               historyPairing = source.pairingID
                               show(.history)
                           }, newTask: newTask, runCommand: { command in
                               guard !locked, fleet.owner(of: ref) === source else { return }
                               if source === remote { runCommand(command) }
                               else { _ = source.send(PhoneRequest(command, source: .shortcut)) }
                           }) { if !home { tools } }
                .environmentObject(source).machinePush(source)
            if taskReply {
                activityDock(compact: compact)
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
            }
        }
    }

    private func workIndex(split: Bool) -> some View {
        ActivityBoard(compact: split || hasHinge, locked: locked, query: $query, selected: $selectedWork,
                      listPosition: $listPosition) { if selectedWork == nil { tools } }
    }

    @ViewBuilder private func workspace(wide: Bool, compact: Bool, homeLeadingInset: CGFloat) -> some View {
        if destination == .activity || destination == .machines {
            HStack(spacing: 0) {
                if destination == .activity && (selectedWork == nil || splitActivity) {
                    workIndex(split: splitActivity)
                        .frame(width: splitActivity ? activityColumn : nil)
                        .background { if splitActivity { Color.workSurface.opacity(0.55).ignoresSafeArea() } }
                    if splitActivity { Divider() }
                }
                if selectedWork != nil || destination == .machines {
                    if let selectedWork, let owner {
                        taskReview(selectedWork, on: owner, compact: hasHinge || compact, home: false)
                            .transition(.opacity)
                    } else if destination == .machines {
                        MachineBoard(wide: wide, compact: compact, page: $section, selected: $selectedWork,
                                     expanded: $expandedSessions,
                                     openActivity: { show(.activity) }, typeRequest: typeRequest,
                                     runCommand: runCommand) { tools }
                            .disabled(locked)
                    }
                }
            }
            .id(destination)
        } else if destination == .home {
            VStack(spacing: 0) {
                DeviceHeader(select: { mac in
                    guard !locked, !remote.commandBusy, mac !== remote else { return }
                    fleet.select(mac)
                }, add: { if !locked { fleet.addMachine() } }, machine: { show(.machines) },
                             settings: { showingSettings = true }) { tools }
                    .padding(.horizontal, wide ? 24 : 19)
                    .padding(.vertical, compact ? 4 : 10)
                    .disabled(locked && !showingDemo && !isPreview)
                // Mirror the clock inset below the header when the dock spans
                // the screen. A side dock instead owns its column outright.
                VStack(spacing: 0) {
                    if let draft, draft.source == .voice(.dictation) {
                        unsentDictation(draft)
                    } else if let draft, !capturing {
                        composer(for: draft, compact: compact)
                    } else {
                        voice(wide: wide, compact: compact)
                        if capturing {
                            Button("Cancel", systemImage: "xmark") { speech.cancel() }
                                .buttonStyle(.glass).controlSize(.large)
                                .accessibilityIdentifier("cancel")
                                .frame(minHeight: compact ? 56 : 76)
                        }
                    }
                }
                .padding(.leading, homeLeadingInset)
            }
        } else {
            VStack(spacing: 0) {
                HStack {
                    Text(destination.title).font(.largeTitle.bold())
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    tools
                }
                .padding(.horizontal, wide ? 24 : 16).padding(.vertical, compact ? 4 : 10)
                Group {
                    if destination == .history {
                        WorkHistory(review: review)
                            .environmentObject(fleet.machines.first { $0.pairingID == historyPairing } ?? remote)
                    } else {
                        DiscoverCommands(runCommand: runCommand)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .disabled(locked)
            }
        }
    }

    private var isPreview: Bool {
        #if DEBUG
        remote.previewMode
        #else
        false
        #endif
    }

    private var showingDemo: Bool {
        #if DEBUG
        speech.demonstrating
        #else
        false
        #endif
    }

    #if DEBUG
    private var previewStep: PreviewStep? {
        guard let items = remote.feed?.items, items.count == 1, let item = items.first else { return nil }
        return PreviewStep(rawValue: item.revision)
    }

    private func showPreviewStep(_ task: WorkItem) {
        let feed = WorkFeed(machine: "sample-mac", items: [task], sources: ["Compi"], unavailable: [], cleanup: true)
        remote.closeSpeakers()
        if capturing { speech.cancel() }
        clearDraft()
        followUp = nil
        remote.preview(nil)
        remote.previewActivity(feed)
        show(.activity, work: remote.feed?.ref(task))
    }

    private func preview(_ scene: PreviewScene) {
        remote.closeSpeakers()
        switch scene {
        case .changed: remote.previewChange(); return
        case .viewOnly: remote.previewReadOnly(); return
        case .answersOff: (owner ?? remote).previewRevokeAnswers(); return
        case .disconnect: (owner ?? remote).previewDisconnect(); return
        case .workFinished, .workFailed: remote.previewFinished(failed: scene == .workFailed); return
        default: break
        }
        if capturing { speech.cancel() }
        clearDraft()
        followUp = nil
        show(.home)
        dismissedResult = false
        visibleSection = "mic"
        remote.preview(nil)
        switch scene {
        case .idle: fleet.machines.forEach { $0.previewIdle() }
        case .changed, .viewOnly, .answersOff, .disconnect, .workFinished, .workFailed: break
        case .coffee:
            var sample = WorkFeed.sample
            let task = PreviewAnswer.coffee("coffee-1")
            sample.items.insert(task, at: 0)
            remote.previewActivity(sample)
            show(.activity, work: remote.feed?.ref(task))
        case .activity, .followUp:
            if scene == .activity { fleet.machines.forEach { $0.previewActivity() } }
            else { remote.previewActivity() }
            if scene == .followUp, let feed = remote.feed, let item = feed.items.first(where: { $0.operation == .followUp }) {
                let ref = feed.ref(item)
                show(.activity, work: ref)
                followUp = WorkDraft(ref: ref)
                speech.demonstrate(listening: true, send: false, sample: "Check it with three panes before we merge.")
            }
        case .listening, .command, .finishing, .noField:
            guard prepareCapture(scene == .command ? .command : .dictation) else { return }
            if scene == .noField { remote.previewMissingField() }
            speech.demonstrate(listening: scene != .finishing, send: !reviewBeforeSending)
        case .running: remote.previewRunning()
        case .approval: remote.previewApproval()
        case .done: remote.previewPlayback(playing: false, request: "Pause Spotify")
        case .error: remote.preview("pending"); remote.preview("blocked", request: "Open Calendar", result: "Allow app control on your Mac.")
        case .tasks: remote.preview("verified", request: "Show my tasks", card: "tasks")
        case .answer:
            remote.preview("answer", request: "What’s a mutex?",
                           result: "A mutex lets one task at a time use a shared resource. Think of the only key to a room: you wait for the person inside to return it before you go in.")
        }
        if showOutcome { visibleSection = "request" }
    }
    #endif

    private var showOutcome: Bool {
        remote.request != nil && !dismissedResult && !reviewing && !capturing && !speakerDrawerOpen
    }

    private var openedDetail: WorkRef? {
        guard scenePhase == .active, !remoteOpen, !showingSettings, !showingProfile, fleet.adding == nil,
              destination == .activity || destination == .machines || showingReview else { return nil }
        return selectedWork
    }

    private var visibleWork: WorkRef? {
        if destination == .home, showOutcome { return remote.homeCommand?.ref }
        return selectedWork
    }

    private func voice(wide: Bool, compact: Bool) -> some View {
        GeometryReader { proxy in
            let height = proxy.size.height
            let width = max(0, min(proxy.size.width - (wide ? 52 : 32), wide ? 450 : 380))
            let outcome = showOutcome
            let idle = !capturing && !speakerDrawerOpen && !outcome
            ScrollView {
                VStack(spacing: 0) {
                    if let notice = remote.notice { Notice(message: notice).id("notice") }
                    if !capturing && !reviewing { workReceipt }
                    if let error = speech.error {
                        Notice(message: error, identifier: "speechError").id("speechError")
                    }
                    if outcome, let request = remote.request {
                        LatestOutcome(request: request, wide: proxy.size.width >= 610, compact: compact || hasHinge,
                                      runCommand: runCommand, edit: { compose(request) }, dismiss: newTask,
                                      review: review)
                            .machinePush(remote)
                            .id("request")
                            .transition(reduced ? .opacity : .opacity.combined(with: .scale(scale: 0.93, anchor: .bottom)).combined(with: .offset(y: 18)))
                    }
                    Spacer(minLength: outcome ? 22 : 6)
                    if showLiveWords && recordingMode == .command && scenePhase == .active && !speech.transcript.isEmpty {
                        Text(verbatim: speech.transcript).font(.title2.weight(.medium)).lineLimit(4)
                            .padding(.bottom, 22).privacySensitive()
                    }
                    VoicePill(speech: speech, status: outcome || remote.commandBusy ? remote.status : nil,
                              width: outcome ? min(width, 126) : width, compact: compact || outcome, sendOnStop: automatic,
                              mode: recordingMode, showLiveWords: showLiveWords && scenePhase == .active,
                              haptics: hapticsEnabled,
                              prepare: prepareCapture, switchToCommand: recording?.intent == .dictation ? switchToCommand : nil,
                              commandOnly: recording?.intent != .dictation,
                              micDisabled: !capturing && remote.busy,
                              speakerDrawer: speakerDrawerOpen ? SpeakerDrawer(bounds: $drawerBounds) : nil,
                              detailMic: outcome)
                        .id("mic").zIndex(1)
                    if idle {
                        Button("Type instead", systemImage: "keyboard", action: typeRequest)
                            .font(.callout.weight(.medium)).foregroundStyle(.secondary)
                            .buttonStyle(ShortcutStyle()).accessibilityIdentifier("keyboard")
                    }
                    if idle, remote.commandBusy, remote.request != nil {
                        Button("Return to task", systemImage: "arrow.uturn.backward") {
                            dismissedResult = false
                            visibleSection = "request"
                        }
                        .buttonStyle(ShortcutStyle()).foregroundStyle(Color.lilac)
                        .accessibilityIdentifier("returnToTask")
                    }
                    if idle {
                        HomeShelf(width: width, compact: compact || height < 550, open: { ref in
                            guard canOpenReview, let source = fleet.owner(of: ref),
                                  source.feed?.item(ref)?.revision == ref.revision else { return }
                            source.dismissWorkAlert()
                            selectedWork = ref
                        }, activity: { show(.activity) }, compose: compose)
                        .padding(.top, height < 550 ? 10 : 34)
                    }
                    if !outcome { Spacer(minLength: 6) }
                }
                .scrollTargetLayout()
                .multilineTextAlignment(.center)
                .padding(.horizontal, wide ? 26 : 16).padding(.vertical, 8)
                .frame(maxWidth: 610, minHeight: height)
                .animation(reduced ? nil : .smooth(duration: 0.32), value: outcome)
                .animation(reduced ? nil : .smooth(duration: 0.24), value: speakerDrawerOpen)
                .frame(maxWidth: .infinity)
            }
            .scrollPosition(id: $visibleSection)
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)
        }
    }

    private var recordingMode: VoiceRecording.Mode? {
        guard capturing, !speech.meteringOnly else { return nil }
        if let recording { return recording.mode(for: speech.transcript, preparation: remote.preparation) }
        return reviewing ? .command : nil
    }

    private func switchToCommand() {
        guard speech.listening, recording?.intent == .dictation else { return }
        recording?.intent = .command
        liveActivity.setCommand(true)
    }

    private func prepareCapture(_ intent: PhoneRequest.Intent) -> Bool {
        guard scenePhase == .active, UIApplication.shared.applicationState == .active, draft == nil,
              !remote.busy, destination != .machines || remote.connected else { return false }
        editing = false
        selection = nil
        remote.closeSpeakers()
        remote.stopReading()
        recording = VoiceRecording(intent: intent, field: intent == .command ? nil : remote.prepareDictation())
        liveActivity.listen(speech: speech, command: intent == .command)
        return true
    }

    private func unsentDictation(_ request: PhoneRequest) -> some View {
        let ready = remote.target(for: request) != nil
        return ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    Label(ready ? "Review dictation" : "Not inserted on \(remote.hostKind)",
                          systemImage: ready ? "text.badge.plus" : "exclamationmark.circle")
                        .font(.headline)
                    Spacer()
                    Button("Discard dictation", systemImage: "xmark", action: clearDraft)
                        .labelStyle(.iconOnly).frame(width: 44, height: 44)
                        .accessibilityIdentifier("cancel")
                }
                if ready {
                    Text(reviewBeforeSending ? "Review before sending is on." : "Your words haven’t been sent. Confirm to insert them in the selected Mac field.")
                        .font(.subheadline).foregroundStyle(.secondary)
                } else {
                    dictationHint(for: request)
                }
                if editingDictation {
                    TextField("Dictation", text: Binding(get: { draft?.original ?? "" }, set: { text in
                        if editingDictation { draft = request.edited(text) }
                    }), axis: .vertical)
                    .lineLimit(1...6).focused($editing).privacySensitive()
                    .onAppear { editing = true }
                } else {
                    Text(verbatim: request.original)
                        .textSelection(.enabled).privacySensitive()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("unsentDictation")
                }
                HStack {
                    Button(editingDictation ? "Done" : "Edit") { editingDictation.toggle() }
                        .buttonStyle(.glass)
                    Spacer()
                    if ready {
                        Button("Insert on Mac") { submit(request) }
                            .foregroundStyle(Color.obsidian)
                            .buttonStyle(.glassProminent)
                            .accessibilityIdentifier("insertDictation")
                    } else {
                        checkField(for: request)
                    }
                }
                .controlSize(.large)
            }
            .padding(20)
            .background(.thinMaterial, in: .rect(cornerRadius: 26))
            .frame(maxWidth: 480)
            .padding()
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder private func checkField(for request: PhoneRequest) -> some View {
        let checking = request.captured.map { remote.preparation == .waiting($0) } ?? false
        if !request.text.isEmpty && remote.connected && remote.dictation && !remote.busy && !checking {
            Button("Check Mac field") {
                // Rechecking a draft never sends, even if the last command just finished.
                guard let id = remote.prepareDictation() else { return }
                editingDictation = false
                draft?.captured = id
            }
            .buttonStyle(.glass).controlSize(.large)
            .accessibilityIdentifier("checkMacField")
        }
    }

    private func dictationHint(for request: PhoneRequest) -> some View {
        Group {
            if remote.isPC {
                Text("Dictation into a PC text field isn’t available. To reply in Compi, open the session and choose Follow up.")
            } else if request.source == .voice(.dictation) && request.text.isEmpty {
                Text("Add the words you want to insert.")
            } else if request.intent == .dictation && request.text.isEmpty {
                Text("Add the words you want to insert after “Dictate”.")
            } else {
                switch remote.preparation?.id == request.captured ? remote.preparation : nil {
                case .waiting:
                    Label("Checking the text field on your Mac…", systemImage: "clock")
                case .ready:
                    Label("Ready to insert in the selected Mac field.", systemImage: "checkmark.circle")
                case .noField(_, let message), .failed(_, let message):
                    Label(message, systemImage: "exclamationmark.circle").foregroundStyle(.orange)
                case nil:
                    if !remote.connected {
                        Text("Reconnect to dictate into a text field on your Mac.")
                    } else if !remote.dictation {
                        Text("Turn on Dictation in Mac Settings → Devices → Advanced access.")
                    } else {
                        Text("Click in the Mac text field, then check it again.")
                    }
                }
            }
        }
        .font(.footnote).foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityIdentifier("dictationHint")
    }

    private func compose(_ text: String) {
        guard !locked else { return }
        remote.closeSpeakers()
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
        guard !locked else { return }
        submit(PhoneRequest(command, source: .shortcut))
    }

    @discardableResult
    private func submit(_ request: PhoneRequest, finishingRecording: Bool = false) -> Bool {
        guard !capturing, scenePhase == .active || finishingRecording,
              remote.send(request, finishingRecording: finishingRecording) else { return false }
        if let suggestion = TaskSuggestion.matching(request) {
            TaskUsage(pairing: remote.pairingID).record(suggestion)
        }
        withAnimation(reduced ? nil : .smooth(duration: 0.32)) {
            clearDraft()
            remote.dismissWorkReceipt()
            show(.home)
            dismissedResult = false
            visibleSection = "request"
        }
        return true
    }

    private func draftField(_ title: String, prompt: String, text: Binding<String>, lines: ClosedRange<Int>) -> some View {
        TextField(title, text: text, selection: $selection,
                  prompt: Text(prompt).foregroundStyle(Color.porcelain.opacity(0.65)), axis: .vertical)
            .textFieldStyle(.plain)
            .lineLimit(lines)
            .focused($editing).tint(Color.lilac)
            .padding(.vertical, 8).padding(.trailing, 8)
            .frame(minHeight: 44, alignment: .leading)
            .contentShape(.rect)
            .privacySensitive()
    }

    private func closeButton(_ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: "xmark").font(.body.weight(.medium))
                .frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain).foregroundStyle(.secondary)
        .accessibilityLabel(label).accessibilityIdentifier("cancel")
    }

    private var keyboardToggle: some View {
        Button {
            editing.toggle()
        } label: {
            Image(systemName: editing ? "keyboard.chevron.compact.down" : "keyboard")
                .font(.title3).frame(width: 48, height: 48).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(editing ? "Hide keyboard" : "Edit draft")
        .accessibilityIdentifier("draftKeyboard")
    }

    private func composer(for request: PhoneRequest, compact: Bool) -> some View {
        let inserting = request.intent == .dictation
        let ready = remote.target(for: request) != nil
        return VStack(spacing: 4) {
            HStack {
                Label(inserting ? "Dictation" : "New task", systemImage: inserting ? "text.cursor" : "square.and.pencil")
                    .font(.headline).foregroundStyle(Color.lilac)
                Spacer()
                closeButton("Discard draft", action: clearDraft)
            }
            .padding(.leading, 8)

            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    draftField("Task", prompt: "Ask a question or give a command…", text: Binding(get: { draft?.original ?? "" }, set: { text in
                        if draft != nil { editDraft(text) }
                    }), lines: compact ? 2...5 : 4...10)
                    .font(.title3)
                    .accessibilityIdentifier("draft")
                    .onAppear { if request.original.isEmpty { editing = true } }
                    if inserting {
                        dictationHint(for: request)
                        if !ready { checkField(for: request) }
                    }
                    if remote.commandBusy {
                        Text("Send when the current task finishes.")
                            .font(.subheadline).foregroundStyle(.secondary)
                            .accessibilityIdentifier("waitingToSend")
                    }
                    if let notice = remote.notice { Notice(message: notice) }
                }
                .padding(.horizontal, 8)
            }
            .background { Color.clear.contentShape(.rect).onTapGesture { editing = true } }
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)

            HStack {
                keyboardToggle
                Spacer()
                if !inserting || !remote.isPC {
                    Button {
                        if let draft { submit(draft) }
                    } label: {
                        HStack {
                            Text(inserting ? "Insert on Mac" : "Send task")
                            Image(systemName: inserting ? "text.badge.plus" : "arrow.up")
                        }
                        .font(.body.weight(.semibold)).frame(minHeight: 32)
                    }
                    .buttonStyle(.glassProminent).controlSize(.large)
                    .tint(Color.lilac).foregroundStyle(Color.obsidian)
                    .disabled(!ready)
                    .accessibilityHint(inserting ? "Insert this text in the captured Mac field" : "Send this task to \(fleet.displayName(remote))")
                    .accessibilityIdentifier("send")
                }
            }
        }
        .frame(maxHeight: compact ? 260 : 400)
        .modifier(DraftPanel(active: true, focused: editing))
        .frame(maxWidth: 550)
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: editing ? .bottom : .center)
    }

    private func clearDraft() {
        editing = false
        selection = nil
        draft = nil
        editingDictation = false
        remote.discardPreparation()
    }
}

private struct DraftPanel: ViewModifier {
    let active: Bool
    let focused: Bool

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: 26, style: .continuous)
        content
            .padding(active ? 10 : 0)
            .background { if active { shape.fill(Color.workSurface) } }
            .overlay {
                if active {
                    shape.strokeBorder(focused ? Color.mercury.opacity(0.65) : Color.porcelain.opacity(0.12))
                        .allowsHitTesting(false)
                }
            }
    }
}

extension Color {
    static let mercury = adaptive(light: 0x6741bb, dark: 0x9c8cff)
    static let lilac = adaptive(light: 0x6035b2, dark: 0xcfc4ff)
    static let obsidian = adaptive(light: 0xf4f5fa, dark: 0x101015)
    static let porcelain = adaptive(light: 0x1c1d2b, dark: 0xfaf8f4)
    static let workSurface = adaptive(light: 0xeeeef5, dark: 0x21212b)
    static let workRemoved = adaptive(light: 0xab304a, dark: 0xff919c)
    static let workFinished = adaptive(light: 0x0a7359, dark: 0x6edbbf)
    static let workRunning = adaptive(light: 0x1f6ba1, dark: 0x8ac9ff)
    static let workFailed = adaptive(light: 0xa23c13, dark: 0xffad68)

    private static func adaptive(light: Int, dark: Int) -> Color {
        Color(uiColor: UIColor { traits in
            let rgb = traits.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                           blue: CGFloat(rgb & 255) / 255, alpha: 1)
        })
    }
}
