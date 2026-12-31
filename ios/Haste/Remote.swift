import AVFAudio
import Combine
import CryptoKit
import Foundation
import Network
import Security
import UIKit

struct MacSnapshot: Codable, Equatable {
    struct App: Codable, Equatable, Identifiable {
        let pid: Int
        let name: String
        let frontmost: Bool
        var id: Int { pid }
    }

    struct Window: Codable, Equatable, Identifiable {
        let id, pid, display: Int
        let minimized: Bool
    }

    struct Display: Codable, Equatable, Identifiable {
        let id, width, height: Int
        let primary: Bool
        var x, y: Int?
        var scale: Double?
        var active: Bool?
    }

    struct TaskInfo: Codable, Equatable, Identifiable {
        let id: UInt64
        let state: String
        let selected: Bool
    }

    let apps: [App]
    let windows: [Window]
    let displays: [Display]
    let tasks: [TaskInfo]
    let truncated: Bool
}

struct SpeakerState: Codable, Equatable {
    var volume: Int?
    var muted: Bool?
}

struct ResultCard: Codable {
    let type: String
    var target: String?
    var muted: Bool?
    var volume: Int?
}

struct Track: Codable, Equatable {
    let player, title, artist: String
    let playing: Bool
    let artID: String?
    var artwork: Data?
    let artworkURL: String?
}

private enum HostPlatform: String, Codable {
    case windows, macos
}

@MainActor
final class Remote: ObservableObject {
    static let sharingHelp = "On your computer, open the copy of Haste you paired with. Go to Settings → Devices and turn on sharing."
    static let networkHelp = "Use the same Wi-Fi and allow Local Network for Haste on iPhone. Check your Mac or Windows firewall so incoming connections are allowed for the copy of Haste you’re using."

    let pairingID: UUID
    let legacyPairing: Bool
    weak var fleet: MachineFleet?

    @Published private(set) var computers: [String] = []
    @Published private(set) var computer: String?
    @Published private var platform: HostPlatform?
    @Published private(set) var pcControls = PCControls()
    var isPC: Bool { platform == .windows }
    var hostKind: String {
        switch platform {
        case .windows: "PC"
        case .macos: "Mac"
        case nil: "computer"
        }
    }
    var hostName: String { computer ?? feed?.machine ?? hostKind }
    var hostSymbol: String { isPC ? "desktopcomputer" : "laptopcomputer" }
    var activityHelp: String {
        if activityAccess == nil { return "Update Haste on your \(hostKind) to share Activity." }
        let section = isPC ? "iPhone access" : "Advanced access"
        return "On your \(hostKind), open Haste → Settings → Devices → \(section) and allow View Activity."
    }
    @Published private(set) var discovering = false
    @Published private(set) var paired = false
    @Published private(set) var connected = false
    @Published private(set) var pairingCode: String?
    @Published private(set) var confirming = false
    @Published private(set) var notice: String?
    @Published private(set) var commandBusy = false
    var busy: Bool { commandBusy || sendingWork }
    @Published private(set) var request: String?
    @Published private(set) var status: String?
    @Published private(set) var result: String?
    @Published private(set) var expanded = false
    @Published private(set) var apps = false
    @Published private(set) var dictation = false
    @Published private(set) var intelligence = false
    @Published private(set) var profileAccess: Bool?
    @Published private(set) var activityAccess: Bool?
    @Published private(set) var agentAnswers: Bool?
    @Published private var agentAnswer: AgentAnswer?
    private var answerReview: WorkRef?
    private var answerTimeout: Task<Void, Never>?
    @Published private(set) var direct = false
    @Published private(set) var reviewPlans: Bool?
    private(set) var lastCommandID: String?
    @Published private(set) var feed: WorkFeed? {
        didSet {
            workGroups = feed.map { Dictionary(grouping: $0.items, by: \.group) } ?? [:]
            sessions = MachineSessions(feed)
            // Machines shows at most three active sessions.
            activeWork = Array((workGroups[.needsYou] ?? []).prefix(3))
            if let working = workGroups[.working] {
                activeWork.append(contentsOf: working.prefix(3 - activeWork.count))
            }
        }
    }
    private(set) var workGroups: [WorkItem.Group: [WorkItem]] = [:]
    private(set) var sessions = MachineSessions(nil)
    private(set) var activeWork: [WorkItem] = []
    var commandItem: WorkItem? {
        guard let pendingID, !adjustingSpeakers else { return nil }
        let id = "haste:\(pendingID.uuidString.lowercased())"
        return feed?.items.first { $0.source == "Haste" && $0.id == id }
    }

    // A tap on this phone’s own command is independent of APNs enrolment.
    // Only an opaque digest can leave the app, never a task ID or title.
    @Published private(set) var commandReview: WorkRef?
    private var lookupDecision: (key: String, plan: Bool)?
    private var commandTap: String?
    private var planTap: PlanTap?
    private var commandTapDeadline: Task<Void, Never>?
    private var reviewBarrier: UUID?
    @Published private(set) var feedError: String?
    @Published private(set) var workAlert: WorkAlert?
    private var confirmationExpiry: Task<Void, Never>?
    @Published private var workReceipt: String? {
        didSet {
            confirmationExpiry?.cancel()
            confirmationExpiry = nil
        }
    }
    private var workTarget: WorkRef?
    @Published private(set) var acceptedReply: WorkRef?

    func receipt(for selection: WorkRef?) -> String? {
        if let target = workTarget {
            guard let selection, target.pairingID == selection.pairingID, target.machine == selection.machine,
                  target.id == selection.id else { return nil }
        }
        return workReceipt
    }

    // Keep short acknowledgements beside the task. Problems stay visible
    // until dismissed, even if they replace a confirmation mid-countdown.
    func inlineReceipt(for selection: WorkRef?) -> String? {
        guard workTarget != nil, sendingWork || confirmationExpiry != nil else { return nil }
        return receipt(for: selection)
    }

    private func confirmWork(_ message: String) {
        workReceipt = message
        confirmationExpiry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(3)) } catch { return }
            self?.workReceipt = nil
        }
    }

    private func noticeForActivity(_ message: String?) {
        workTarget = nil
        workReceipt = message
    }
    #if HASTE_PUSH
    weak var push: ActivityPush?
    private var pushVersion: Int?
    private var liveVersion: Int?
    var supportsPush: Bool { connected && activityAccess == true && pushVersion == 1 }
    var supportsWorkLive: Bool { supportsPush && liveVersion == 1 }
    @Published private(set) var pendingWatch: WorkRef?
    private static let watchRequest = "Asking your Mac to watch these workers…"
    private var watchTimeout: Task<Void, Never>?
    #endif
    var viewingWork: WorkRef?
    private(set) var lastContact: Date?
    private var watchingActivity = false
    private var activityTimeout: Task<Void, Never>?
    // A command can wait for a decision from this same phone. Work directions
    // have a separate ID, deadline and lookup cadence, never replacing it.
    @Published private var pendingWork: WorkAction?
    private var workID: UUID?
    private var workTimer: Task<Void, Never>?
    private var workPolls = 0
    private var remainingResults: ArraySlice<(ref: WorkRef, text: String)> = []
    private var interruptedClear = false
    var sendingWork: Bool { pendingWork != nil }
    private var submittedWork: [String: WorkRef] = [:]
    @Published private(set) var profile: MacProfile?
    @Published private(set) var profileError: String?
    @Published private var profileID: UUID?
    var loadingProfile: Bool { profileID != nil }
    private var profileTimeout: Task<Void, Never>?
    @Published private(set) var preparation: FieldPreparation?
    private(set) var requestTarget: RequestTarget?
    private var preparationTimer: Task<Void, Never>?
    private var targetExpiry: ContinuousClock.Instant?
    @Published private(set) var discover: Discovery?
    @Published private(set) var braveTabs = BraveTabs.unsupported
    private var tabsExpiry: Task<Void, Never>?
    var canOpenBraveTab: Bool { connected && braveTabs == .ready }
    @Published private(set) var card: ResultCard?
    @Published private(set) var showingSpeakers = false
    @Published private(set) var speakers: SpeakerState?
    @Published private(set) var speakerError: String?
    private var adjustingSpeakers = false
    var canAdjustVolume: Bool {
        active && showingSpeakers && connected && expanded && (!busy || adjustingSpeakers)
    }
    private var queuedVolume: Int?
    @Published private(set) var tracks: [String: Track] = [:]
    @Published private(set) var icons: [Int: UIImage] = [:]
    private var stagedIcons: [Int: UIImage] = [:]
    private var stagedTracks: [String: Track] = [:]
    // During a layout transition SwiftUI can show two cards for the same player.
    private var visiblePlayers: [String: Int] = [:]
    private var discardRefresh = false
    @Published private(set) var snapshot: MacSnapshot?
    @Published private(set) var snapshotError: String?

    private var active = false
    private var refreshTimer: Task<Void, Never>?
    private var refreshing = false

    private var credential: Credential? {
        didSet { privateRoute = credential?.privateAddress.flatMap(PrivateRoute.init) }
    }
    @Published private(set) var privateRoute: PrivateRoute?
    private var usingPrivateRoute: Bool {
        if case .hostPort? = connection?.endpoint { return true }
        return false
    }
    var routeName: String { usingPrivateRoute ? "Tailscale IP" : "Bonjour" }
    private var browser: NWBrowser?
    private var endpoints: [String: NWEndpoint] = [:]
    private var connection: NWConnection?
    private var peer: Peer?
    private var input = Data()
    private var timer: Task<Void, Never>?
    private var reconnectTimer: Task<Void, Never>?
    private var reconnectDelay = 1
    private var forgetting = false
    private var pendingID: UUID?
    private var polls = 0
    private var reader: AVSpeechSynthesizer?
    private(set) var webReply = false
    #if DEBUG
    private(set) var previewMode = false
    private var previewReply: Task<Void, Never>?
    private var previewSpeakers = SpeakerState(volume: 63, muted: false)
    private static let previewQueue = ["Midnight City", "Reunion", "Wait"]
    private var previewSong = 0
    private var previewFeed: WorkFeed?
    private var previewMissAnswer = ProcessInfo.processInfo.arguments.contains("-preview-missing-answer")
    private var previewReviewToken: String { "preview-\(computer ?? "Mac")" }
    #endif

    func stopReading() {
        reader?.stopSpeaking(at: .immediate)
        reader = nil
    }

    init(notice: String? = nil) {
        pairingID = UUID()
        legacyPairing = false
        self.notice = notice
    }

    private init(id: UUID, credential: Credential) {
        pairingID = id
        legacyPairing = credential.legacyID != nil
        self.credential = credential
        privateRoute = credential.privateAddress.flatMap(PrivateRoute.init)
        computer = credential.name
        platform = credential.platform
        paired = true
    }

    static func restorePairings() throws -> [Remote] {
        #if DEBUG
        let arguments = ProcessInfo.processInfo.arguments
        let fleet = arguments.contains("-preview-fleet")
        if fleet || arguments.contains("-preview-paired") || arguments.contains("-preview-activity") {
            let first = Remote()
            first.loadPreview("MacBook Pro")
            var previews = [first]
            if fleet {
                let studio = Remote()
                studio.loadPreview("Mac Studio")
                previews.append(studio)
            }
            if fleet || arguments.contains("-preview-activity") {
                for remote in previews {
                    remote.previewActivity()
                    if arguments.contains("-preview-idle-only") {
                        remote.previewFeed?.items.removeAll { $0.group != .idle }
                    }
                }
                if arguments.contains("-preview-offline") {
                    first.connected = false
                    first.notice = "Connecting securely…"
                }
            }
            return previews
        }
        #endif
        return try Credential.load().map { Remote(id: $0.id, credential: $0.credential) }
    }

    #if DEBUG
    private func loadPreview(_ name: String) {
        previewMode = true
        platform = .macos
        paired = true
        connected = true
        computer = name
        expanded = true
        apps = true
        dictation = true
        intelligence = true
        profileAccess = true
        braveTabs = .ready
        let sampleApps: [MacSnapshot.App] = [
            .init(pid: 101, name: "Brave Browser", frontmost: true),
            .init(pid: 102, name: "Compi", frontmost: false),
            .init(pid: 106, name: "Discord", frontmost: false),
            .init(pid: 105, name: "Obsidian", frontmost: false),
            .init(pid: 104, name: "Xcode", frontmost: false),
            .init(pid: 103, name: "Spotify", frontmost: false),
        ]
        for app in sampleApps {
            icons[app.pid] = UIImage(named: "PreviewApp-\(app.name)")
        }
        snapshot = MacSnapshot(
            apps: sampleApps,
            windows: [
                .init(id: 1, pid: 101, display: 1, minimized: false),
                .init(id: 2, pid: 102, display: 1, minimized: false),
                .init(id: 3, pid: 103, display: 2, minimized: false),
                .init(id: 4, pid: 104, display: 2, minimized: false),
            ],
            displays: [
                .init(id: 1, width: 3024, height: 1964, primary: true, x: 0, y: 0, scale: 2, active: true),
                .init(id: 2, width: 5120, height: 2880, primary: false, x: 1512, y: 0, scale: 2, active: false),
            ],
            tasks: [.init(id: 1, state: "running", selected: true),
                    .init(id: 2, state: "approval", selected: false)],
            truncated: false
        )
        previewTrack(playing: true)
    }

    private func previewTrack(playing: Bool) {
        tracks["Spotify"] = Track(player: "Spotify", title: Self.previewQueue[previewSong], artist: "M83",
                                  playing: playing, artID: nil, artworkURL: nil)
    }

    func previewPlayback(playing: Bool, request: String) {
        previewTrack(playing: playing)
        preview("verified", request: request, result: playing ? "Playback resumed" : "Playback paused", card: "media")
        card?.target = "Spotify"
    }

    func preview(_ status: String?, request: String? = nil, result: String? = nil, card: String? = nil) {
        guard previewMode else { return }
        previewReply?.cancel()
        if status == nil {
            requestTarget = nil
            workTimer?.cancel()
            workID = nil
            pendingWork = nil
            remainingResults = []
            acceptedReply = nil
            noticeForActivity(nil)
        }
        if status != "pending" && status != "approval" { pendingID = nil }
        notice = nil
        self.request = request
        self.result = result
        self.card = card.map { ResultCard(type: $0) }
        discover = status == "discover" ? Discovery(
            phrases: ["Can you hear me?", "What’s running?", "How many displays?", "What’s playing?"],
            groups: ["Voice", "Apps", "Displays", "Media"], tabs: .ready) : nil
        commandBusy = status == "pending" || status == "approval"
        self.status = status
    }

    private var previewSample: WorkFeed {
        guard computer == "Mac Studio" else { return .sample }
        let now = UInt64(Date.now.timeIntervalSince1970 * 1000)
        return WorkFeed(machine: "sample-studio", items: [
            WorkItem(id: "review", revision: "review-1", title: "Review phone approvals", source: "Compi",
                     harness: "Claude Code", model: "Opus 4.6", project: "Haste", state: "working",
                     detail: "Reading 12 files", updated_ms: now - 240_000, workers: [], choices: [],
                     evidence: .init(steps: ["Compare changes", "Trace approvals", "Read notifications"],
                                     files: ["Remote.swift", "command.rs", "WorkFeed.swift", "activity.rs",
                                             "Home.swift", "WorkDetail.swift", "feed.rs", "ActivityBoard.swift",
                                             "ActivityCard.swift", "HomeWork.swift", "ActivityTests.swift", "WorkFeedTests.swift"]
                                         .map { .init(name: $0, edited: false) })),
            WorkItem(id: "render", revision: "render-1", title: "Render product demo", source: "Haste",
                     harness: "Haste", model: nil, project: "Blender", state: "working",
                     detail: "Frame 86 of 120", updated_ms: now - 480_000, workers: [], action: "stop", choices: []),
            WorkItem(id: "notes", revision: "notes-1", title: "Save release notes", source: "Haste",
                     harness: "Haste", model: nil, project: "Notes", state: "finished",
                     detail: "Saved to the Haste folder in Notes.", updated_ms: now - 960_000, workers: [], choices: [])
        ], sources: ["Compi", "Haste"], unavailable: [], cleanup: true)
    }

    func previewActivity(_ sample: WorkFeed? = nil) {
        guard previewMode else { return }
        submittedWork.removeAll()
        acceptedReply = nil
        noticeForActivity(nil)
        activityAccess = true
        agentAnswers = true
        direct = true
        reviewPlans = true
        #if HASTE_PUSH && targetEnvironment(simulator)
        // Preview a compatible Mac without enrolling for notifications.
        pushVersion = 1
        liveVersion = 1
        #endif
        previewFeed = sample ?? previewSample
        previewFeed?.pairingID = pairingID
        if active { watchActivity() }
        dismissWorkAlert()
    }

    func previewIdle() {
        guard previewMode else { return }
        preview(nil)
        lastCommandID = nil
        let machine = previewFeed?.machine ?? "sample-mac"
        previewActivity(WorkFeed(machine: machine, items: [], sources: previewFeed?.sources ?? [], unavailable: [], cleanup: true))
    }

    func previewDisconnect() {
        guard previewMode else { return }
        connected = false
        clearActivity()
    }

    func previewRevokeAnswers() {
        guard previewMode else { return }
        agentAnswers = false
        clearAnswer()
    }

    func previewReadOnly() {
        guard previewMode, var sample = previewFeed else { return }
        direct = false
        reviewPlans = false
        for index in sample.items.indices {
            if sample.items[index].action == "answer" { sample.items[index].detail = "Waiting in Compi" }
            sample.items[index].action = nil
            sample.items[index].choices = []
        }
        previewFeed = sample
        receiveActivity(sample)
    }

    func previewFinished(failed: Bool) {
        guard previewMode, var sample = previewFeed,
              let index = sample.items.firstIndex(where: { $0.state == "working" }) else { return }
        sample.items[index].state = failed ? "failed" : "finished"
        sample.items[index].detail = failed ? "Two regression tests failed" : "Turn finished"
        let previous = sample.items[index].evidence
        sample.items[index].evidence = WorkEvidence(steps: Array((previous?.steps ?? []).suffix(3)) + [failed ? "Blocked" : "Done"],
                                                   passed: failed ? 40 : 42, failed: failed ? 2 : 0,
                                                   changes: previous?.changes, files: previous?.files, more_files: previous?.more_files)
        sample.items[index].action = failed || sample.items[index].source == "Haste" ? nil : WorkAction.followUp.rawValue
        if sample.items[index].id == commandItem?.id {
            preview(failed ? "blocked" : "verified", request: request, result: sample.items[index].detail)
        }
        sample.items[index].choices = []
        sample.items[index].revision = UUID().uuidString
        previewFeed = sample
        receiveActivity(sample)
    }

    func previewChange() {
        guard previewMode, var sample = previewFeed else { return }
        for index in sample.items.indices where sample.items[index].operation != nil {
            sample.items[index].state = "working"
            sample.items[index].detail = "Checking the new layout"
            sample.items[index].evidence = nil
            sample.items[index].revision = UUID().uuidString
            sample.items[index].action = nil
            sample.items[index].choices = []
        }
        previewFeed = sample
        receiveActivity(sample)
    }

    func previewMissingField() {
        guard previewMode, let id = preparation?.id else { return }
        preparation = .noField(id, "No text field selected on your Mac.")
    }

    func previewApproval() {
        guard previewMode else { return }
        let id = UUID()
        var sample = previewSample
        sample.items[0] = WorkItem(id: "haste:\(id.uuidString.lowercased())", revision: "plan-1",
            title: "Restore split panes", source: "Haste", harness: "Haste", model: nil, project: "Compi",
            state: "waiting", detail: """
            Plan: Restore the layout when Compi reopens?
            Save the size and folder of each pane when Compi closes.
            Reopen the same layout. If a folder is missing, use the project folder.
            Test reopening with two and three panes.
            """, updated_ms: UInt64(Date.now.timeIntervalSince1970 * 1000), workers: [],
            action: "answer", choices: ["No, cancel", "Yes, run plan"])
        pendingID = id
        lastCommandID = sample.items[0].id
        preview("approval", request: "Restore split panes", result: "Review this request in Activity.")
        previewActivity(sample)
    }

    func previewRunning() {
        guard previewMode else { return }
        preview("pending", request: "Arrange my windows", result: "Working on your Mac…")
        // Simulate the Mac confirming a long-running request until the scene changes.
        previewReply = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(2)) } catch { return }
                guard let self, status == "pending" else { return }
                status = "pending"
            }
        }
    }

    private func previewSend(_ request: PhoneRequest) {
        let text = request.intent == .dictation ? String(request.text) : request.original
        preview("pending", request: text, result: "Working on your Mac…")
        previewReply = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(900)) } catch { return }
            guard let self, !Task.isCancelled else { return }
            let words = text.lowercased()
            if case .dictation = requestTarget {
                preview("verified", request: text, result: "Preview · Text inserted.")
            } else if words.contains("what can you do") {
                preview("discover", request: text)
            } else if words.contains("hear me") {
                preview("reply", request: text, result: "I can hear you.")
            } else if words == "volume up" || words == "volume down" {
                let level = min(100, max(0, (previewSpeakers.volume ?? 0) + (words == "volume up" ? 10 : -10)))
                previewSpeakers.volume = level
                preview("verified", request: text, result: "System output volume set to \(level)%.", card: "speakers")
            } else if words == "mute speakers" || words == "unmute speakers" {
                let muted = words == "mute speakers"
                preview("verified", request: text, result: muted ? "System output muted." : "System output unmuted.", card: "speakers")
                previewSpeakers.muted = muted
            } else if words == "pause spotify" || words == "resume spotify" || words == "play spotify" {
                previewPlayback(playing: words != "pause spotify", request: text)
            } else if words == "previous track in spotify" || words == "next track in spotify" {
                let count = Self.previewQueue.count
                previewSong = (previewSong + (words.hasPrefix("next") ? 1 : count - 1)) % count
                previewTrack(playing: true)
                preview("verified", request: text, card: "media")
            } else if words.contains("playing") {
                preview("verified", request: text, card: "media")
            } else if text == braveCommand {
                preview("verified", request: text, result: "Preview · Opened a new Brave tab.", card: "browser")
            } else if let snapshot, let app = snapshot.apps.first(where: { text == "Show \($0.name)" }) {
                let apps = snapshot.apps.map { MacSnapshot.App(pid: $0.pid, name: $0.name, frontmost: $0.pid == app.pid) }
                self.snapshot = MacSnapshot(apps: apps, windows: snapshot.windows, displays: snapshot.displays,
                                            tasks: snapshot.tasks, truncated: snapshot.truncated)
                preview("verified", request: text, result: "Preview · Showing \(app.name).", card: "app")
                card?.target = app.name
            } else if words.contains("display") {
                preview("verified", request: text, card: "displays")
            } else if words.contains("task") {
                preview("verified", request: text, card: "tasks")
            } else if words.contains("running") || words.contains("apps") {
                preview("verified", request: text, card: "apps")
            } else {
                preview("verified", request: text, result: "Preview · \(text)")
            }
        }
    }
    #endif

    func setActive(_ active: Bool, preservingRecording: Bool) {
        self.active = active
        if active {
            watchActivity()
        } else {
            clearProfile()
            closeSpeakers()
            if watchingActivity { write(Frame(type: "unwatch_activity", activityVersion: WorkFeed.version), timeout: nil) }
            clearActivity()
        }
        #if DEBUG
        if previewMode { return }
        #endif
        if active {
            #if HASTE_PUSH
            push?.activated()
            #endif
            if paired { start() }
            refresh()
        } else {
            #if HASTE_PUSH
            push?.suspended()
            #endif
            if paired { stopDiscovery() }
            stopReading()
            if !preservingRecording { discardPreparation() }
            refreshTimer?.cancel()
            discardRefresh = refreshing
            clearInventory()
        }
    }

    // Suspended TCP connections can look healthy after the Mac restarts.
    // Keep any outstanding request ID for lookup, never for resubmission.
    func enteredBackground() {
        #if DEBUG
        if previewMode { return }
        #endif
        guard !forgetting else { return }
        stopDiscovery()
        close()
    }

    private func watchActivity() {
        guard active, connected, activityAccess == true else { return }
        #if DEBUG
        if previewMode {
            watchingActivity = true
            receiveActivity(previewFeed)
            resolveCommandTap()
            return
        }
        #endif
        guard !watchingActivity else { return }
        watchingActivity = true
        write(Frame(type: "watch_activity", activityVersion: WorkFeed.version), timeout: nil)
        armActivityTimeout()
    }

    // The server refreshes even an unchanged feed every eight seconds. A
    // silent connection must not keep a live Send button indefinitely.
    private func armActivityTimeout() {
        activityTimeout?.cancel()
        activityTimeout = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(20)) } catch { return }
            guard let self, !Task.isCancelled, watchingActivity else { return }
            disconnected()
        }
    }

    private func clearActivity() {
        clearAnswer()
        activityTimeout?.cancel()
        activityTimeout = nil
        watchingActivity = false
        reviewBarrier = nil
        commandReview = nil
        planTap = nil
        if !remainingResults.isEmpty {
            interruptedClear = true
            remainingResults = []
        }
        feed = nil
        feedError = nil
        workAlert = nil
    }

    // Unlike viewingWork (which also suppresses alerts for Home cards), only
    // the open detail can request an answer. A fold doesn't change that target.
    func reviewAnswer(_ ref: WorkRef?) {
        answerReview = ref
        synchronizeAnswer()
    }

    func answer(for ref: WorkRef) -> AgentAnswer.State? {
        guard agentAnswer?.ref == ref, answerReview == ref else { return nil }
        return agentAnswer?.state
    }

    func retryAnswer(_ ref: WorkRef) {
        guard answerReview == ref, answer(for: ref) == .unavailable else { return }
        clearAnswer()
        synchronizeAnswer()
    }

    private func clearAnswer() {
        answerTimeout?.cancel()
        answerTimeout = nil
        if agentAnswer != nil { agentAnswer = nil }
    }

    private func synchronizeAnswer() {
        guard active, connected, watchingActivity, activityAccess == true, reviewBarrier == nil,
              UIApplication.shared.isProtectedDataAvailable, UIApplication.shared.applicationState == .active,
              let ref = answerReview, ref.pairingID == pairingID,
              let source = AgentAnswer.source(for: ref, in: feed, allowed: agentAnswers) else {
            clearAnswer()
            return
        }
        if agentAnswer?.ref == ref, agentAnswer?.source == source { return }
        clearAnswer()
        let read = AgentAnswer(ref: ref, source: source)
        agentAnswer = read
        #if DEBUG
        if previewMode {
            let text = previewMissAnswer ? nil : PreviewAnswer.text(for: ref)
            previewMissAnswer = false
            receiveAnswer(Frame(type: "agent_answer", id: read.id, text: text,
                                activityVersion: WorkFeed.version, work: ref.id, revision: ref.revision))
            return
        }
        #endif
        let id = read.id
        answerTimeout = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(10)) } catch { return }
            guard let self, agentAnswer?.id == id else { return }
            agentAnswer?.expire()
            answerTimeout = nil
        }
        write(Frame(type: "read_answer", id: id, activityVersion: WorkFeed.version,
                    work: ref.id, revision: ref.revision), timeout: nil)
    }

    private func receiveAnswer(_ frame: Frame) {
        guard let read = agentAnswer, read.state == .loading, read.ref == answerReview,
              active, connected, watchingActivity, activityAccess == true, reviewBarrier == nil,
              UIApplication.shared.isProtectedDataAvailable, UIApplication.shared.applicationState == .active,
              AgentAnswer.source(for: read.ref, in: feed, allowed: agentAnswers) == read.source else { return }
        agentAnswer?.receive(version: frame.activityVersion, id: frame.id, work: frame.work,
                             revision: frame.revision, text: frame.message == nil ? frame.text : nil)
        if agentAnswer?.state != .loading {
            answerTimeout?.cancel()
            answerTimeout = nil
        }
    }

    func dismissWorkAlert() {
        workAlert = nil
    }

    func dismissWorkReceipt() {
        if pendingWork == nil { workReceipt = nil }
    }

    private func receiveActivity(_ next: WorkFeed?) {
        guard active, watchingActivity, activityAccess == true else { return }
        defer { synchronizeAnswer() }
        guard var next, next.valid, direct || !next.items.contains(where: { $0.action != nil || !$0.choices.isEmpty }) else {
            feed = nil
            workAlert = nil
            feedError = "Activity unavailable. Check Haste on your \(hostKind)."
            return
        }
        next.pairingID = pairingID
        if feedError != nil { feedError = nil }
        guard next != feed else { return }
        // Keep the replay fence while the same item is still actionable. A
        // later revision is a new decision, not a retry of this one.
        if !submittedWork.isEmpty {
            for item in next.items {
                if let previous = submittedWork[item.id], previous.revision != item.revision {
                    submittedWork[item.id] = nil
                }
            }
        }
        if let alert = next.alert(comparedTo: feed, viewing: viewingWork) {
            workAlert = alert
        } else if let alert = workAlert {
            let current = next.item(alert.ref)
            if current?.revision != alert.ref.revision || current?.state != alert.state { workAlert = nil }
        }
        feed = next
    }

    #if HASTE_PUSH
    func sendPushToken(_ token: String) {
        guard supportsPush else { return }
        write(Frame(type: "push", token: token, pushVersion: 1,
                    liveIDs: supportsWorkLive && !token.isEmpty ? push?.live.ids : nil), timeout: nil)
    }

    func sendWorkLive(id: UUID, token: String, start: WorkRef? = nil) {
        guard supportsWorkLive, start == nil || start?.pairingID == pairingID else { return }
        write(Frame(type: "work_live", id: id, token: token, liveVersion: 1,
                    work: start?.id, revision: start?.revision), timeout: nil)
    }

    #endif

    private var reviewToken: String? {
        #if DEBUG
        if previewMode { return previewReviewToken }
        #endif
        return credential?.token
    }

    // Immutable attributes bind an ActivityKit instance to a single pairing
    // and task. Only the rotating content reference includes the revision.
    func workKey(_ ref: WorkRef, state: String? = nil) -> String? {
        guard ref.pairingID == pairingID, let reviewToken else { return nil }
        var hash = SHA256()
        let pairing = SHA256.hash(data: Data(reviewToken.utf8))
        pairing.withUnsafeBytes { hash.update(bufferPointer: $0) }
        hash.update(data: Data("\0\(ref.machine)\0\(ref.id)".utf8))
        if let state { hash.update(data: Data("\0\(ref.revision)\0\(state)".utf8)) }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    var decision: (key: String, plan: Bool)? {
        guard connected, direct, reviewPlans != false, pendingID != nil else { return nil }
        // The full feed is deliberately unsubscribed when the screen locks.
        // A lookup for this same command can still carry its opaque locator.
        guard active, let feed else { return lookupDecision }
        guard let item = commandItem, item.operation == .answer,
              let key = workKey(feed.ref(item), state: item.state) else { return nil }
        return (key, item.isPlan)
    }

    func openCommandReview(_ key: String, plan: PlanTap? = nil) {
        guard paired else { return }
        planTap = plan
        commandReview = nil
        commandTap = key
        commandTapDeadline?.cancel()
        commandTapDeadline = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
            guard let self, commandTap == key else { return }
            commandTap = nil
            planTap = nil
            noticeForActivity("Couldn’t verify this decision. Reconnect and check Activity.")
        }
        #if DEBUG
        if previewMode { resolveCommandTap(); return }
        #endif
        if active && connected && activityAccess != true { resolveCommandTap() }
        else { refreshForNotification() }
    }

    func finishCommandReview(deferred: Bool) {
        if !deferred, let ref = commandReview { planTap?.submit(to: self, ref: ref) }
        planTap = nil
        commandReview = nil
        if deferred { noticeForActivity("Finish your current review, then open this decision in Activity.") }
    }

    private func resolveCommandTap() {
        guard let key = commandTap, active, UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable, reviewBarrier == nil else { return }
        commandTap = nil
        commandTapDeadline?.cancel()
        guard let ref = reviewTarget(key), feed?.item(ref)?.source == "Haste" else {
            planTap = nil
            noticeForActivity("This decision changed or is no longer shared. Check Activity for the latest update.")
            return
        }
        commandReview = ref
    }

    func refreshForNotification() {
        // A tap can arrive after activation. Wait for a new authenticated
        // snapshot, even if it is byte-for-byte identical to the last one.
        guard active, connected, watchingActivity else { return }
        reviewBarrier = feed?.cleanup == true ? UUID() : nil
        #if HASTE_PUSH
        if supportsWorkLive { reviewBarrier = UUID() }
        #endif
        clearAnswer()
        write(Frame(type: "unwatch_activity", id: reviewBarrier, activityVersion: WorkFeed.version), timeout: nil)
        watchingActivity = false
        watchActivity()
    }

    func reviewTarget(_ key: String) -> WorkRef? {
        guard active, connected, watchingActivity, activityAccess == true, feedError == nil, reviewBarrier == nil,
              UIApplication.shared.isProtectedDataAvailable, UIApplication.shared.applicationState == .active,
              let reviewToken else { return nil }
        return feed?.notificationTarget(key, pairingToken: reviewToken)
    }

    #if HASTE_PUSH
    func notificationTarget(_ key: String) -> WorkRef? {
        supportsPush ? reviewTarget(key) : nil
    }

    func showWorkerMilestone(_ key: String) -> Bool {
        guard let ref = notificationTarget(key) else { return false }
        if feed?.item(ref)?.state == "working", viewingWork?.pairingID != pairingID || viewingWork?.id != ref.id {
            workAlert = WorkAlert(ref: ref, state: "working")
        }
        return true
    }

    func watchWorkers(_ ref: WorkRef) {
        guard ref.pairingID == pairingID, active, supportsPush, watchingActivity, push?.enabled == true, !busy, pendingWatch == nil,
              UIApplication.shared.applicationState == .active, UIApplication.shared.isProtectedDataAvailable,
              let item = feed?.item(ref), item.revision == ref.revision, item.canWatchWorkers else { return }
        pendingWatch = ref
        workTarget = ref
        workReceipt = Self.watchRequest
        write(Frame(type: "watch_workers", pushVersion: 1, work: ref.id, revision: ref.revision), timeout: nil)
        watchTimeout = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(12)) } catch { return }
            self?.finishWatch("Your Mac didn’t confirm the worker notification.")
        }
    }

    private func finishWatch(_ message: String) {
        watchTimeout?.cancel()
        watchTimeout = nil
        pendingWatch = nil
        if workReceipt == Self.watchRequest { workReceipt = message }
    }
    #endif

    private var canDirect: Bool {
        active && connected && watchingActivity && direct && activityAccess == true && !sendingWork &&
            UIApplication.shared.applicationState == .active && UIApplication.shared.isProtectedDataAvailable
    }

    var canCleanUp: Bool { canDirect && feed?.cleanup == true }

    func canRespond(_ ref: WorkRef) -> Bool {
        guard ref.pairingID == pairingID, canDirect, submittedWork[ref.id] != ref, let item = feed?.item(ref),
              item.revision == ref.revision, item.operation != nil else { return false }
        if isPC && !item.supportsPCAction { return false }
        if item.source == "Haste" && item.operation == .answer && reviewPlans == false { return false }
        // Older Macs serialize all requests behind the current command.
        return !commandBusy || feed?.cleanup == true
    }

    func clearResults(_ displayed: [WorkItem], on machine: String, pairingID: UUID) {
        guard self.pairingID == pairingID, canCleanUp else { return }
        let batches = WorkFeed.resultBatches(displayed, on: machine, pairingID: pairingID)
        guard let first = batches.first else { return }
        interruptedClear = false
        remainingResults = batches.dropFirst()
        if !respond(first.ref, action: .clear, text: first.text) {
            remainingResults = []
            noticeForActivity("Activity changed. Check the results before clearing them.")
        }
    }

    @discardableResult
    func respond(_ ref: WorkRef, action: WorkAction, text: String) -> Bool {
        let cleanup = action == .dismiss || action == .clear
        guard cleanup ? canCleanUp : canRespond(ref),
              feed?.permits(ref, action: action, text: text, direct: direct) == true else { return false }
        let id = UUID()
        let frame = Frame(type: "direct_work", id: id, text: text, work: ref.id, revision: ref.revision, action: action.rawValue)
        workTarget = cleanup ? nil : ref
        guard let line = frame.line else {
            workReceipt = "This reply is too long. Shorten it before sending."
            return false
        }
        stopReading()
        if !cleanup { submittedWork[ref.id] = ref }
        acceptedReply = nil
        pendingWork = action
        workID = id
        workPolls = 0
        workReceipt = switch action {
        case .dismiss: "Dismissing…"
        case .clear: "Clearing results…"
        case .stop: "Requesting stop…"
        default: "Sending…"
        }
        #if DEBUG
        if previewMode {
            workTimer = Task { [weak self] in
                do { try await Task.sleep(for: .milliseconds(600)) } catch { return }
                guard let self, workID == id else { return }
                previewDirection(ref, action: action, text: text)
            }
            return true
        }
        #endif
        sendWork(line)
        return true
    }

    #if DEBUG
    private func previewDirection(_ ref: WorkRef, action: WorkAction, text: String) {
        guard var sample = previewFeed, sample.permits(ref, action: action, text: text, direct: direct),
              let index = sample.items.firstIndex(where: { $0.id == ref.id }) else { return workResult("blocked") }
        if action == .dismiss || action == .clear { sample.history = sample.recentResults }
        switch action {
        case .dismiss:
            sample.items.remove(at: index)
        case .clear:
            guard let pairs = try? JSONDecoder().decode([[String]].self, from: Data(text.utf8)) else { return workResult("blocked") }
            let ids = Set(pairs.map { $0[0] })
            sample.items.removeAll { ids.contains($0.id) }
        case .followUp where ref.id == "coffee" && ["coffee-1", "coffee-2"].contains(ref.revision):
            sample.items[index] = PreviewAnswer.coffee(ref.revision == "coffee-1" ? "coffee-2" : "coffee-3")
        default:
            let native = sample.items[index].source == "Haste"
            let declined = native && action == .answer && text == sample.items[index].choices.first
            let stopped = action == .stop || declined
            sample.items[index].state = stopped ? "cancelled" : "working"
            sample.items[index].detail = declined ? "Request declined" : stopped ? "Turn cancelled" : "Checking the change"
            sample.items[index].evidence = nil
            sample.items[index].action = native && !stopped ? "stop" : nil
            sample.items[index].choices = []
            sample.items[index].revision = UUID().uuidString
            if ref.id == commandItem?.id {
                preview(stopped ? "blocked" : "pending", request: request, result: sample.items[index].detail)
            }
        }
        previewFeed = sample
        receiveActivity(sample)
        workResult("verified")
    }
    #endif

    private func sendWork(_ line: Data) {
        workTimer?.cancel()
        workTimer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
            self?.disconnected()
        }
        sendLine(line, timeout: nil)
    }

    private func lookupWork() {
        guard connected, let workID, let line = Frame(type: "lookup", id: workID).line else { return }
        sendWork(line)
    }

    private func workResult(_ status: String) {
        guard let action = pendingWork else { return }
        workTimer?.cancel()
        if status == "pending", workPolls < 310 {
            workPolls += 1
            let delay = workPolls <= 3 ? 150 : 1000
            workTimer = Task { [weak self] in
                do { try await Task.sleep(for: .milliseconds(delay)) } catch { return }
                self?.lookupWork()
            }
            return
        }
        workTimer = nil
        pendingWork = nil
        workID = nil
        if status == "verified", action == .clear, let next = remainingResults.popFirst() {
            if respond(next.ref, action: .clear, text: next.text) { return }
            remainingResults = []
            workReceipt = "Activity changed. Review the remaining results before clearing them."
            return
        }
        remainingResults = []
        switch status {
        case "verified":
            if action == .answer || action == .followUp { acceptedReply = workTarget }
            switch action {
            case .dismiss: confirmWork("Dismissed from Activity.")
            case .clear where interruptedClear:
                workReceipt = "Cleanup was interrupted. Check the remaining results."
            case .clear: confirmWork("Results cleared.")
            case .stop: confirmWork("Stop requested")
            case .answer: confirmWork("Answer sent")
            case .followUp: confirmWork("Follow-up sent")
            }
        case "blocked":
            switch action {
            case .stop: workReceipt = "Stop blocked. Check the session on your \(hostKind)."
            case .dismiss, .clear: workReceipt = "Activity changed or cleanup was blocked. Review the latest update."
            default: workReceipt = "Reply blocked. Check the original session on your \(hostKind)."
            }
        default: workReceipt = "Outcome unknown. Check the original session before sending again."
        }
    }

    // Profile reads are independent of commands and inventory. Closing the
    // view invalidates even a reply already in flight on this connection.
    func requestProfile() {
        guard connected, profileAccess == true, !loadingProfile else { return }
        #if DEBUG
        if previewMode {
            profile = MacProfile(days: 30, statistics: true, words: 8642, tasks: 129, successes: 121,
                                 apps: [.init(name: "Compi", tasks: 48), .init(name: "Brave Browser", tasks: 34),
                                        .init(name: "Spotify", tasks: 19), .init(name: "Xcode", tasks: 12)],
                                 vocabulary: ["Haste", "Compi", "Parakeet", "SwiftUI", "WebKit"], vocabularyCount: 5)
            return
        }
        #endif
        guard UIApplication.shared.applicationState == .active else { return }
        let id = UUID()
        profileID = id
        profileError = nil
        write(Frame(type: "profile", id: id), timeout: nil)
        profileTimeout = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(10)) } catch { return }
            guard let self, profileID == id else { return }
            clearProfile()
            profileError = "Your Mac didn’t respond. Try again."
        }
    }

    func clearProfile() {
        profileTimeout?.cancel()
        profileTimeout = nil
        profileID = nil
        profile = nil
        profileError = nil
    }

    private func clearInventory() {
        snapshot = nil
        snapshotError = nil
        icons.removeAll()
        stagedIcons.removeAll()
        tracks.removeAll()
        stagedTracks.removeAll()
    }

    func showPlayer(_ player: String, visible: Bool) {
        #if DEBUG
        if previewMode { return }
        #endif
        if visible {
            visiblePlayers[player, default: 0] += 1
            if visiblePlayers[player] == 1 {
                // A snapshot already in flight cannot include this player's metadata.
                discardRefresh = refreshing
                refresh()
            }
        } else if let count = visiblePlayers[player], count > 1 {
            visiblePlayers[player] = count - 1
        } else {
            visiblePlayers[player] = nil
            tracks[player] = nil
        }
    }

    func openSpeakers() {
        guard expanded, connected, !busy, !showingSpeakers else { return }
        showingSpeakers = true
        #if DEBUG
        if previewMode {
            speakers = previewSpeakers
            return
        }
        #endif
        // An older snapshot won't contain the requested output state.
        discardRefresh = refreshing
        refresh()
    }

    func closeSpeakers() {
        guard showingSpeakers else { return }
        showingSpeakers = false
        queuedVolume = nil
        speakers = nil
        speakerError = nil
    }

    func setVolume(_ level: Int) {
        guard canAdjustVolume, let current = speakers?.volume, current != level else { return }
        if adjustingSpeakers {
            // Keep only the latest position, never a backlog of relative steps.
            queuedVolume = level
            speakers?.volume = level
        } else {
            adjustSpeakers(volume: level)
        }
    }

    func toggleMute() {
        guard let muted = speakers?.muted else { return }
        adjustSpeakers(muted: !muted)
    }

    private func adjustSpeakers(volume: Int? = nil, muted: Bool? = nil) {
        guard active, showingSpeakers, connected, expanded, !busy else { return }
        speakerError = nil
        if let volume { speakers?.volume = volume }
        #if DEBUG
        if previewMode {
            if let muted { speakers?.muted = muted }
            if let speakers { previewSpeakers = speakers }
            return
        }
        #endif
        let id = UUID()
        adjustingSpeakers = true
        pendingID = id
        polls = 0
        commandBusy = true
        write(Frame(type: "speakers", id: id, volume: volume, muted: muted))
    }

    // Use the command receipt and lookup timers, but never publish a task,
    // replace the previous answer or start a Live Activity for a slider drag.
    private func speakerResult(_ frame: Frame) {
        if frame.status == "pending", polls < 30 {
            polls += 1
            after(0.1) { $0.lookup() }
            return
        }
        pendingID = nil
        adjustingSpeakers = false
        commandBusy = false
        let next = queuedVolume
        queuedVolume = nil
        guard showingSpeakers else { return }
        discardRefresh = refreshing
        guard frame.status == "verified", let card = frame.card, card.type == "speakers" else {
            speakers = nil
            speakerError = frame.status == "pending" ? "Check the volume on your Mac." : frame.message
            refresh()
            return
        }
        speakers = SpeakerState(volume: card.volume, muted: card.muted)
        if let next { setVolume(next) }
    }

    // Inventory and command responses can interleave. Never reset the command
    // deadline, queue multiple captures or send a command from a refresh.
    func refresh() {
        #if DEBUG
        if previewMode { return }
        #endif
        guard active, connected, expanded else { return }
        refreshTimer?.cancel()
        if !refreshing {
            var query = Frame(type: "snapshot")
            if showingSpeakers { query.read_speakers = true }
            query.icons = Array(icons.keys)
            query.players = Dictionary(uniqueKeysWithValues: visiblePlayers.keys.lazy.map { ($0, self.tracks[$0]?.artID ?? "") })
            guard let line = query.line else { return }
            refreshing = true
            sendLine(line, timeout: nil)
        }
        refreshTimer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(10)) } catch { return }
            self?.disconnected()
        }
    }

    private func receivedSnapshot(_ frame: Frame) {
        refreshing = false
        refreshTimer?.cancel()
        if discardRefresh {
            discardRefresh = false
            stagedIcons.removeAll()
            stagedTracks.removeAll()
            refresh()
            return
        }
        guard active else { return }
        if showingSpeakers && !adjustingSpeakers {
            if speakers != frame.speakers { speakers = frame.speakers }
            if frame.speakers == nil {
                speakerError = frame.message ?? "Update Haste on your Mac to control volume."
            } else if snapshotError != nil {
                speakerError = nil
            }
        }
        let filledBatch = stagedIcons.count == 8
        if let next = frame.snapshot {
            // Drop icons when a process exits or its PID is reused. Never
            // apply an attachment to an earlier inventory or another Mac.
            if !stagedIcons.isEmpty || snapshot?.apps != next.apps {
                var updated = stagedIcons
                let names = Dictionary(uniqueKeysWithValues: next.apps.lazy.map { ($0.pid, $0.name) })
                for app in snapshot?.apps ?? [] where names[app.pid] == app.name {
                    if let image = icons[app.pid] { updated[app.pid] = image }
                }
                if icons != updated { icons = updated }
            }
            let current = stagedTracks.filter { visiblePlayers[$0.key] != nil }
            if tracks != current { tracks = current }
            stagedTracks.removeAll()
            stagedIcons.removeAll()
            if snapshot != next { snapshot = next }
        } else {
            clearInventory()
        }
        if snapshotError != frame.message { snapshotError = frame.message }
        refreshTimer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(filledBatch ? 1 : 3)) } catch { return }
            self?.refresh()
        }
    }

    func setPrivateRoute(_ route: PrivateRoute?) -> Bool {
        guard active, paired, !forgetting, var credential else { return false }
        credential.privateAddress = route?.address
        guard credential.update(id: pairingID) else { return false }
        self.credential = credential
        // Never keep using a removed address. Preserve any pending request ID
        // across the switch, just as for an interrupted network connection.
        if usingPrivateRoute { close() }
        if !connected { reconnect() }
        return true
    }

    @discardableResult
    private func connectPrivately() -> Bool {
        guard active, paired, !forgetting, credential != nil, connection == nil, let privateRoute else { return false }
        connect(to: privateRoute.endpoint)
        return true
    }

    // Called on activation as well as by the discovery button. Never replace a live session.
    func start() {
        guard let fleet, connection == nil, browser == nil else { return }
        #if DEBUG
        if fleet.previewing {
            if !previewMode { notice = "Leave preview mode to pair a computer." }
            return
        }
        #endif
        if fleet.keychainUnavailable {
            fleet.retryKeychain(startDiscovery: true)
            return
        }
        reconnectTimer?.cancel()
        reconnectTimer = nil
        let browser = NWBrowser(for: .bonjour(type: "_haste._tcp", domain: "local."), using: .tcp)
        self.browser = browser
        discovering = true
        browser.stateUpdateHandler = { [weak self, weak browser] state in
            MainActor.assumeIsolated {
                guard let self, let browser, self.browser === browser else { return }
                switch state {
                case .waiting, .failed:
                    if self.connectPrivately() { return }
                    self.notice = "Check Wi-Fi. In the iPhone Settings app, open Apps → Haste and turn on Local Network."
                    if case .failed = state {
                        self.stopDiscovery()
                        self.scheduleReconnect()
                    }
                case .ready:
                    if self.privateRoute == nil {
                        self.notice = self.paired ? Self.sharingHelp : nil
                    } else if self.reconnectDelay == 1 {
                        self.notice = "Looking for your \(self.hostKind) on the local network…"
                    }
                default: break
                }
            }
        }
        browser.browseResultsChangedHandler = { [weak self, weak browser] results, _ in
            MainActor.assumeIsolated {
                guard let self, let browser, self.browser === browser else { return }
                self.endpoints.removeAll(keepingCapacity: true)
                for result in results {
                    if case let .service(name, _, _, _) = result.endpoint {
                        self.endpoints[name] = result.endpoint
                    }
                }
                self.computers = self.endpoints.keys.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
                if let name = self.credential?.name, let endpoint = self.endpoints[name] {
                    self.connect(to: endpoint)
                }
            }
        }
        browser.start(queue: .main)
        if privateRoute != nil {
            // Discovery and backoff are mutually exclusive. stopDiscovery()
            // cancels this deadline as soon as a local connection starts.
            reconnectTimer = Task { [weak self, weak browser] in
                do { try await Task.sleep(for: .seconds(2)) } catch { return }
                guard !Task.isCancelled, let self, let browser, self.browser === browser else { return }
                self.reconnectTimer = nil
                self.connectPrivately()
            }
        }
    }

    private func stopDiscovery() {
        reconnectTimer?.cancel()
        reconnectTimer = nil
        browser?.cancel()
        browser = nil
        discovering = false
        endpoints.removeAll()
        computers = []
    }

    // Bonjour can briefly return the previous port while the Mac is restarting.
    // Only transport failures retry. Never retry pairing, forgetting or bad pins.
    private func scheduleReconnect() {
        guard active, paired, !forgetting, reconnectTimer == nil else { return }
        let delay = reconnectDelay
        reconnectDelay = min(15, 2 * delay)
        reconnectTimer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(delay)) } catch { return }
            guard !Task.isCancelled, let self, self.active, self.paired, !self.forgetting else { return }
            self.reconnectTimer = nil
            self.start()
        }
    }

    func reconnect() {
        #if DEBUG
        if previewMode {
            connected = true
            notice = nil
            watchActivity()
            return
        }
        #endif
        guard !connected, !forgetting, paired || connection == nil else { return }
        // The button must also interrupt a stalled connection attempt.
        if connection != nil { close() }
        stopDiscovery()
        reconnectDelay = 1
        start()
    }

    func pair(_ name: String) {
        guard !paired, connection == nil, let endpoint = endpoints[name] else { return }
        computer = name
        connect(to: endpoint)
    }

    func confirm() {
        guard pairingCode != nil, !confirming else { return }
        confirming = true
        write(Frame(type: "confirm"), timeout: 120)
    }

    func cancelPairing() {
        guard !paired, !forgetting, fleet?.keychainUnavailable != true else { return }
        close()
        stopDiscovery()
        notice = nil
    }

    func forget() {
        guard paired, !forgetting else { return }
        #if DEBUG
        if previewMode {
            previewReply?.cancel()
            previewFeed = nil
            removePairing("Pairing removed.")
            return
        }
        #endif
        #if HASTE_PUSH
        push?.forget()
        #endif
        if connected {
            requestRemoval()
        } else {
            removePairing("Forgot this \(hostKind) on iPhone. Also remove the phone in Haste → Settings → Devices on your \(hostKind).")
        }
    }

    private func requestRemoval() {
        discardPreparation()
        forgetting = true
        stopSnapshots()
        connected = false
        commandBusy = true
        notice = "Removing this iPhone from the \(hostKind)…"
        write(Frame(type: "forget"), timeout: 5)
    }

    private func removePairing(_ message: String) {
        close()
        #if HASTE_PUSH
        push?.forget()
        #endif
        stopDiscovery()
        if let credential, !credential.delete(id: pairingID) {
            notice = "Couldn’t remove the pairing from Keychain. Unlock your iPhone and try Forget again."
            return
        }
        TaskUsage(pairing: pairingID).clear()
        let interrupted = pendingID != nil || sendingWork
        pendingID = nil
        lastCommandID = nil
        pendingWork = nil
        workID = nil
        commandTap = nil
        commandTapDeadline?.cancel()
        submittedWork.removeAll()
        acceptedReply = nil
        noticeForActivity(nil)
        credential = nil
        lastContact = nil
        request = nil
        result = nil
        status = nil
        paired = false
        computer = nil
        notice = interrupted ? "\(message) The last request’s outcome is unknown. Check your \(hostKind) before sending again." : message
        platform = nil
        fleet?.didForget(self)
    }

    // Capture before audio or when a typed request first says “Dictate”.
    // Preparation never queues text or shares the request's lookup timer.
    func prepareDictation() -> UUID? {
        guard active, connected, dictation, !busy else { return nil }
        let id = UUID()
        let expiry = ContinuousClock.now.advanced(by: .seconds(180))
        targetExpiry = expiry
        #if DEBUG
        if previewMode {
            preparation = .ready(id)
            return id
        }
        #endif
        preparation = .waiting(id)
        notice = nil
        preparationTimer?.cancel()
        preparationTimer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(12)) } catch { return }
            guard self?.preparation == .waiting(id) else { return }
            self?.preparation = .failed(id, "The Mac didn’t confirm a text field. Click in the field and try again.")
        }
        write(Frame(type: "prepare", id: id), timeout: nil)
        return id
    }

    private func prepared(_ frame: Frame) {
        // A cancelled capture's reply can arrive during the next recording.
        guard let id = frame.id, preparation == .waiting(id), let expiry = targetExpiry else { return }
        preparationTimer?.cancel()
        let outcome = FieldPreparation(prepared: id, message: frame.message, noField: frame.noField)
        preparation = outcome
        if case .failed = outcome { return }
        preparationTimer = Task { [weak self] in
            do { try await Task.sleep(until: expiry, clock: .continuous) } catch { return }
            guard self?.preparation?.id == id else { return }
            self?.preparation = .failed(id, "The Mac text field expired. Select the field again.")
        }
    }

    func discardPreparation() {
        guard let preparation else { return }
        clearPreparation()
        guard connected else { return }
        write(Frame(type: "discard", id: preparation.id), timeout: nil)
    }

    private func clearPreparation() {
        preparationTimer?.cancel()
        preparationTimer = nil
        targetExpiry = nil
        if preparation != nil { preparation = nil }
    }

    func target(for request: PhoneRequest, finishingRecording: Bool = false) -> RequestTarget? {
        guard active || finishingRecording, connected, !busy else { return nil }
        if request.source == .shortcut, request.text == braveCommand, !canOpenBraveTab { return nil }
        let valid = dictation && targetExpiry.map { ContinuousClock.now < $0 } == true
        return request.target(preparation: valid ? preparation : nil)
    }

    func send(_ request: PhoneRequest, finishingRecording: Bool = false) -> Bool {
        guard let target = target(for: request, finishingRecording: finishingRecording) else { return false }
        #if DEBUG
        if previewMode {
            clearPreparation()
            requestTarget = target
            lastCommandID = nil
            previewSend(request)
            return true
        }
        #endif
        let text = String(request.text)
        let id: UUID
        let type: String
        switch target {
        case .command: id = UUID(); type = "command"
        case .dictation(let capture): id = capture; type = "dictate"
        }
        guard let line = Frame(type: type, id: id, text: text).line else {
            notice = "This request is too long. Shorten it and try again."
            return false
        }
        if target == .command { discardPreparation() } else { clearPreparation() }
        notice = nil
        stopReading()
        webReply = false
        requestTarget = target
        self.request = request.intent == .dictation ? text : request.original
        discover = nil
        card = nil
        pendingID = id
        lastCommandID = target == .command ? "haste:\(id.uuidString.lowercased())" : nil
        lookupDecision = nil
        status = "pending"
        result = "Waiting for the \(hostKind)…"
        commandBusy = true
        polls = 0
        sendLine(line, timeout: 15)
        return true
    }

    // A timeout, reconnect or pending result can only query the original ID.
    private func lookup() {
        guard let pendingID, connected else { return }
        commandBusy = true
        if !adjustingSpeakers && status != "pending" && status != "approval" {
            status = "pending"
            result = "Checking the outcome on the \(hostKind)…"
        }
        write(Frame(type: "lookup", id: pendingID))
    }

    private func connect(to endpoint: NWEndpoint) {
        stopDiscovery()
        let peer = Peer(expectedPin: credential?.pin)
        self.peer = peer
        let connection = NWConnection(to: endpoint, using: peer.parameters())
        self.connection = connection
        notice = usingPrivateRoute ? "Connecting securely via Tailscale IP…" : "Connecting securely…"
        connection.viabilityUpdateHandler = { [weak self, weak connection] viable in
            guard !viable else { return }
            MainActor.assumeIsolated {
                guard let self, let connection, self.connection === connection, self.connected else { return }
                self.disconnected()
            }
        }
        if usingPrivateRoute {
            connection.betterPathUpdateHandler = { [weak self, weak connection] available in
                guard available else { return }
                MainActor.assumeIsolated {
                    guard let self, let connection, self.connection === connection, self.active, self.connected,
                          !self.busy, self.preparation == nil else { return }
                    // A better path (e.g. Wi-Fi returning) can make Bonjour reachable again.
                    self.close()
                    self.start()
                }
            }
        }
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            MainActor.assumeIsolated {
                guard let self, let connection, self.connection === connection else { return }
                switch state {
                case .ready:
                    self.handshake()
                case .failed, .cancelled:
                    self.disconnected()
                case .waiting:
                    self.notice = self.usingPrivateRoute
                        ? "Waiting for your \(self.hostKind). Check that both devices are connected to Tailscale."
                        : "Waiting for the \(self.hostKind). \(Self.networkHelp)"
                default: break
                }
            }
        }
        armTimeout(privateRoute != nil && !usingPrivateRoute ? 5 : 12)
        connection.start(queue: .main)
    }

    private func handshake() {
        guard peer?.pin != nil else {
            fail("Couldn’t verify the \(hostKind)’s identity. No credentials were sent.")
            return
        }
        if let credential {
            write(Frame(type: "auth", token: credential.token))
        } else if let nonce = peer?.nonce {
            #if targetEnvironment(simulator)
            let name = "iPhone Simulator"
            #else
            let device = UIDevice.current
            let deviceName = device.name.components(separatedBy: .controlCharacters).joined(separator: " ")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let name = deviceName.isEmpty || deviceName.utf8.count > 256 ? device.model : deviceName
            #endif
            write(Frame(type: "pair", name: name, model: Self.model, nonce: nonce))
        }
        receive()
    }

    private static var model: String {
        #if targetEnvironment(simulator)
        return ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? UIDevice.current.model
        #else
        var system = utsname()
        guard uname(&system) == 0 else { return UIDevice.current.model }
        return withUnsafeBytes(of: system.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        #endif
    }

    private func receive() {
        guard let connection else { return }
        connection.receive(minimumIncompleteLength: 1, maximumLength: Frame.replyLimit + 1 - input.count) {
            [weak self, weak connection] data, _, complete, error in
            MainActor.assumeIsolated {
                guard let self, let connection, self.connection === connection else { return }
                if let data {
                    self.input.append(data)
                    while let end = self.input.firstIndex(of: 10) {
                        guard let frame = try? JSONDecoder().decode(Frame.self, from: self.input[..<end]),
                              frame.version == 1 else {
                            self.fail("Incompatible response. Update Haste on both devices and reconnect.")
                            return
                        }
                        self.input.removeSubrange(...end)
                        self.handle(frame)
                        guard self.connection === connection else { return }
                    }
                    guard self.input.count <= Frame.replyLimit else {
                        self.fail("The \(self.hostKind) sent a response that was too long.")
                        return
                    }
                }
                if complete || error != nil { self.disconnected() }
                else { self.receive() }
            }
        }
    }

    private func handle(_ frame: Frame) {
        if connected { lastContact = .now }
        if frame.type == "error" {
            if frame.code == "unauthorized", paired {
                removePairing("This \(hostKind) no longer authorizes this iPhone. Pair again to reconnect.")
            } else {
                fail(frame.message ?? "The \(hostKind) couldn’t complete the request.")
            }
            return
        }
        if forgetting {
            if frame.type == "forgotten" {
                if paired {
                    removePairing("Pairing removed from both devices.")
                } else {
                    close()
                    notice = "Couldn’t save this pairing in Keychain. Unlock your iPhone and pair again."
                }
            }
            return
        }
        switch frame.type {
        case "compare" where !paired && pairingCode == nil:
            pairingCode = peer?.code
            notice = nil
            armTimeout(120)
        case "paired" where confirming:
            guard let name = computer, let pin = peer?.pin, let token = frame.token, !token.isEmpty else {
                fail("The computer didn’t return a valid pairing. Pair again.")
                return
            }
            let credential = Credential(name: name, pin: pin, token: token, platform: frame.hostPlatform)
            guard credential.save(id: pairingID) else {
                // The host already authorized us. Don't strand a credential we can't use.
                pairingCode = nil
                confirming = false
                requestRemoval()
                return
            }
            #if HASTE_PUSH
            push?.forget()
            #endif
            self.credential = credential
            request = nil
            status = nil
            result = nil
            paired = true
            fleet?.didPair(self)
            authenticated(frame)
        case "ready" where paired && !connected:
            authenticated(frame)
        case "braveTabs" where connected:
            updateTabs(BraveTabs(status: frame.braveTabs))
        case "agent_answer" where connected:
            receiveAnswer(frame)
        case "activity" where connected:
            guard active, watchingActivity, activityAccess == true else { return }
            armActivityTimeout()
            receiveActivity(frame.activityVersion == WorkFeed.version && frame.message == nil ? frame.feed : nil)
            resolveCommandTap()
            #if HASTE_PUSH
            if reviewBarrier == nil { push?.receivedSnapshot() }
            #endif
        case "unwatch_activity" where connected:
            if frame.id == reviewBarrier { reviewBarrier = nil }
        #if HASTE_PUSH
        case "work_live" where connected:
            guard supportsWorkLive, frame.liveVersion == 1, let id = frame.id, let enabled = frame.enabled else { return }
            push?.live.confirmed(id: id, enabled: enabled, message: frame.message)
        case "push" where connected:
            guard supportsPush, frame.pushVersion == 1, let enabled = frame.enabled else { return }
            push?.confirmed(enabled: enabled, message: frame.message)
        case "watch_workers" where connected:
            guard supportsPush, frame.pushVersion == 1, let ref = pendingWatch,
                  ref.id == frame.work, ref.revision == frame.revision, let message = frame.message else { return }
            finishWatch(message)
        #endif
        case "profile":
            guard connected, active, profileAccess == true, let id = profileID, id == frame.id else { return }
            clearProfile()
            if let data = frame.profile {
                profile = data
            } else {
                profileError = frame.message ?? "Couldn’t read your profile."
            }
        case "icon" where connected && expanded && refreshing:
            if active, !discardRefresh, stagedIcons.count < 8, let pid = frame.pid,
               let data = frame.image, let image = thumbnail(data, size: 96) {
                stagedIcons[pid] = image
            }
        case "track" where connected && expanded && refreshing:
            if active, !discardRefresh, var track = frame.track, visiblePlayers[track.player] != nil {
                if track.artwork == nil, let id = track.artID, tracks[track.player]?.artID == id {
                    track.artwork = tracks[track.player]?.artwork
                }
                stagedTracks[track.player] = track
            }
        case "snapshot" where connected && expanded && refreshing:
            receivedSnapshot(frame)
        case "prepared" where connected:
            prepared(frame)
        case "result" where connected:
            guard let id = frame.id, id == pendingID || id == workID, let status = frame.status, let message = frame.message,
                  ["verified", "blocked", "unknown", "pending"].contains(status) else {
                fail("The \(hostKind) returned an unexpected result. Reconnect to check the outcome.")
                return
            }
            if id == workID {
                workResult(status)
                return
            }
            timer?.cancel()
            if adjustingSpeakers {
                speakerResult(frame)
                return
            }
            let kind = status == "verified" || (status == "pending" && frame.kind == "approval") ? frame.kind : nil
            webReply = kind == "chat" || kind == "chatAloud"
            if direct, status == "pending", kind == "approval",
               let key = frame.reference, ReviewLink.command.url(key) != nil {
                lookupDecision = (key, frame.plan == true)
            } else {
                lookupDecision = nil
            }
            self.status = webReply ? "answer" : kind ?? status
            if kind == "chatAloud", active, fleet?.selected === self, intelligence, requestTarget == .command,
               UIApplication.shared.applicationState == .active {
                reader = AVSpeechSynthesizer()
                reader?.speak(AVSpeechUtterance(string: message))
            }
            result = message
            discover = kind == "discover"
                ? Discovery(phrases: frame.examples ?? [], groups: frame.groups ?? [], tabs: braveTabs) : nil
            card = status == "verified" ? frame.card : nil
            // Keep checking through the Mac's five-minute approval and execution deadline.
            if status == "pending" && polls < 310 {
                polls += 1
                // Short local actions often finish just after the first lookup.
                // Keep the one-second cadence for long tasks and approvals.
                after(polls <= 3 && kind != "approval" ? 0.15 : 1) { $0.lookup() }
            } else {
                if status == "pending" {
                    self.status = "unknown"
                    result = "The \(hostKind) hasn’t confirmed the outcome. Check your \(hostKind) before sending again."
                }
                pendingID = nil
                commandBusy = false
                if status == "verified", kind == nil { refresh() }
            }
        default:
            fail("Unexpected response. Update Haste on both devices and reconnect.")
        }
    }

    private func authenticated(_ frame: Frame) {
        timer?.cancel()
        reconnectDelay = 1
        pairingCode = nil
        confirming = false
        // A legacy pairing learns its platform only after authenticating. Keep
        // the last known identity if an older host omits it on reconnect.
        if let learned = frame.hostPlatform, var saved = credential, saved.platform != learned {
            saved.platform = learned
            if saved.update(id: pairingID) { credential = saved }
        }
        platform = frame.hostPlatform ?? platform ?? .macos
        if isPC {
            pcControls = PCControls(uptime: frame.uptime == true, systemInfo: frame.systemInfo == true, media: frame.media == true)
        }
        expanded = !isPC && frame.expanded == true
        apps = !isPC && frame.apps == true
        dictation = !isPC && frame.dictation == true
        intelligence = !isPC && frame.intelligence == true
        profileAccess = isPC ? nil : frame.profileAccess
        connected = true
        notice = nil
        lastContact = .now
        activityAccess = frame.activityVersion == WorkFeed.version ? frame.activity == true : nil
        agentAnswers = frame.agentAnswers.map { activityAccess == true && $0 }
        direct = activityAccess == true && frame.direct == true
        reviewPlans = isPC ? false : frame.reviewPlans.map { direct && $0 }
        watchActivity()
        #if HASTE_PUSH
        pushVersion = isPC ? nil : frame.pushVersion
        liveVersion = isPC ? nil : frame.liveVersion
        if !supportsWorkLive { push?.live.endAll() }
        push?.synchronize()
        push?.checkTap()
        #endif
        // Old Macs reject unknown requests. Only subscribe when advertised.
        if !isPC, frame.braveTabs == "checking" {
            updateTabs(.checking)
            write(Frame(type: "watchtabs"), timeout: nil)
        }
        if activityAccess != true { resolveCommandTap() }
        lookup()
        lookupWork()
        refresh()
    }

    private func updateTabs(_ status: BraveTabs) {
        if braveTabs != status {
            braveTabs = status
            discover?.updateTabs(status)
        }
        // The Mac reports every five seconds. A stale connection must not
        // leave an actionable shortcut, or disturb a pending request's lookup.
        tabsExpiry?.cancel()
        tabsExpiry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(12)) } catch { return }
            guard let self, !Task.isCancelled else { return }
            self.braveTabs = .offline
            self.discover?.updateTabs(.offline)
        }
    }

    private func write(_ frame: Frame, timeout: Int? = 12) {
        guard let line = frame.line else {
            fail("Couldn’t prepare the request for the \(hostKind).")
            return
        }
        sendLine(line, timeout: timeout)
    }

    private func sendLine(_ line: Data, timeout: Int?) {
        guard let connection else { return }
        if let timeout { armTimeout(timeout) }
        connection.send(content: line, completion: .contentProcessed { [weak self, weak connection] error in
            guard error != nil else { return }
            MainActor.assumeIsolated {
                guard let self, let connection, self.connection === connection else { return }
                self.disconnected()
            }
        })
    }

    private func after(_ seconds: Double, _ action: @escaping @MainActor (Remote) -> Void) {
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds))
            guard !Task.isCancelled, let self else { return }
            action(self)
        }
    }

    private func armTimeout(_ seconds: Int) {
        after(Double(seconds)) { $0.disconnected() }
    }

    private func disconnected() {
        if peer?.rejected == true {
            fail(usingPrivateRoute
                 ? "The private address didn’t match your paired \(hostKind). Check the address and port in Away access. No credentials were sent."
                 : "The \(hostKind)’s identity changed. Check the \(hostKind) before forgetting it and pairing again.")
        } else if paired && !forgetting {
            let wasPrivate = usingPrivateRoute
            let failedLocalAttempt = !connected && !wasPrivate
            close()
            if failedLocalAttempt && connectPrivately() { return }
            notice = wasPrivate
                ? "Can’t reach your \(hostKind). Check Tailscale on both devices, the address and port in Away access, and sharing in Haste. Retrying…"
                : "Reconnecting to your \(hostKind)…"
            scheduleReconnect()
        } else if !paired && confirming {
            fail("Pairing was interrupted. Check Haste → Settings → Devices on your computer before pairing again.")
        } else if !paired {
            fail("Couldn’t pair. Choose Pair iPhone in Haste → Settings → Devices on your computer. \(Self.networkHelp)")
        } else {
            fail("Couldn’t connect. \(Self.sharingHelp) \(Self.networkHelp)")
        }
    }

    private func fail(_ message: String) {
        if forgetting {
            if paired {
                removePairing("Forgot this \(hostKind) on iPhone. Check Haste → Settings → Devices on your \(hostKind) to finish removing the phone.")
            } else {
                close()
                notice = "Couldn’t save this pairing in Keychain. Remove the phone in Haste → Settings → Devices on your computer, then pair again."
            }
            return
        }
        close()
        notice = message
    }

    private func stopSnapshots() {
        refreshTimer?.cancel()
        refreshTimer = nil
        refreshing = false
        clearPreparation()
        if isPC { pcControls = PCControls() }
        expanded = false
        apps = false
        dictation = false
        intelligence = false
        profileAccess = nil
        clearProfile()
        activityAccess = nil
        agentAnswers = nil
        direct = false
        reviewPlans = nil
        clearActivity()
        #if HASTE_PUSH
        pushVersion = nil
        liveVersion = nil
        push?.disconnected()
        if pendingWatch != nil { finishWatch("Connection lost. Worker notification not confirmed.") }
        #endif
        tabsExpiry?.cancel()
        tabsExpiry = nil
        braveTabs = .unsupported
        discover = nil
        card = nil
        discardRefresh = false
        visiblePlayers.removeAll()
        clearInventory()
    }

    private func close() {
        closeSpeakers()
        if adjustingSpeakers {
            adjustingSpeakers = false
            pendingID = nil
        }
        stopSnapshots()
        stopReading()
        timer?.cancel()
        timer = nil
        connection?.cancel()
        connection = nil
        peer = nil
        input.removeAll()
        connected = false
        pairingCode = nil
        confirming = false
        forgetting = false
        commandBusy = false
        if !paired { computer = nil }
        workTimer?.cancel()
        if pendingWork != nil {
            workReceipt = "Connection lost. Reconnect to check the Activity request."
        }
        if pendingID == nil {
            request = nil
            status = nil
            result = nil
        } else {
            status = "unknown"
            result = "Connection lost. Reconnect to check the outcome without sending again."
        }
    }
}

private struct Frame: Codable {
    static let limit = 8192
    static let replyLimit = 64 * 1024
    var version = 1
    let type: String
    var id: UUID?
    var text: String?
    var name: String?
    var model: String?
    var nonce: String?
    var token: String?
    var status: String?
    var message: String?
    var code: String?
    var platform: String?
    var uptime, systemInfo, media: Bool?
    var expanded: Bool?
    var apps: Bool?
    var dictation: Bool?
    var noField: Bool?
    var intelligence: Bool?
    var profileAccess: Bool?
    var profile: MacProfile?
    var activityVersion: Int?
    #if HASTE_PUSH
    var pushVersion: Int?
    var liveVersion: Int?
    var liveIDs: [UUID]?
    var enabled: Bool?
    #endif
    var activity, direct: Bool?
    var agentAnswers: Bool?
    var reviewPlans: Bool?
    var feed: WorkFeed?
    var work, revision, action: String?
    var reference: String?
    var plan: Bool?
    var braveTabs: String?
    var kind: String?
    var examples: [String]?
    var groups: [String]?
    var card: ResultCard?
    var read_speakers: Bool?
    var speakers: SpeakerState?
    var volume: Int?
    var muted: Bool?
    var icons: [Int]?
    var players: [String: String]?
    var pid: Int?
    var image: Data?
    var track: Track?
    var snapshot: MacSnapshot?

    var hostPlatform: HostPlatform? {
        if let platform { return HostPlatform(rawValue: platform) }
        // Pre-platform Windows hosts advertised these three flags even when off.
        return uptime != nil && systemInfo != nil && media != nil ? .windows : nil
    }

    var line: Data? {
        guard var data = try? JSONEncoder().encode(self), data.count <= Self.limit else { return nil }
        data.append(10)
        return data
    }
}

// Each TLS attempt owns its verification result. Bonjour names never establish trust.
@MainActor
private final class Peer {
    let expectedPin: Data?
    let nonce: String?
    private(set) var pin: Data?
    private(set) var code: String?
    private(set) var rejected = false

    init(expectedPin: Data?) {
        self.expectedPin = expectedPin
        nonce = expectedPin == nil ? SymmetricKey(size: .bits256).withUnsafeBytes {
            $0.map { String(format: "%02x", $0) }.joined()
        } : nil
    }

    func parameters() -> NWParameters {
        let tls = NWProtocolTLS.Options()
        let options = tls.securityProtocolOptions
        sec_protocol_options_set_min_tls_protocol_version(options, .TLSv12)
        sec_protocol_options_set_tls_resumption_enabled(options, false)
        sec_protocol_options_set_verify_block(options, { [weak self] _, trust, complete in
            let trust = sec_trust_copy_ref(trust).takeRetainedValue()
            guard let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate], let leaf = chain.first else {
                complete(false)
                return
            }
            let der = SecCertificateCopyData(leaf) as Data
            complete(MainActor.assumeIsolated { self?.verify(der) ?? false })
        }, .main)
        return NWParameters(tls: tls)
    }

    private func verify(_ der: Data) -> Bool {
        let digest = Data(SHA256.hash(data: der))
        if let trustedPin = expectedPin ?? pin, digest != trustedPin {
            rejected = true
            return false
        }
        pin = digest
        if let nonce {
            var hash = SHA256()
            hash.update(data: der)
            hash.update(data: Data(nonce.utf8))
            let bytes = hash.finalize().prefix(6)
            code = bytes.enumerated().map { index, byte in
                (index == 2 || index == 4 ? "-" : "") + String(format: "%02x", byte)
            }.joined()
        }
        return true
    }
}

private struct Credential: Codable {
    let name: String
    let pin: Data
    let token: String
    var platform: HostPlatform?
    var privateAddress: String?

    // New accounts are UUIDs. The original item keeps its account and access
    // policy; one atomic update gives it a stable ID without copying its token.
    var legacyID: UUID?
    private static let legacyAccount = "paired-mac"

    private static var service: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Haste.Remote"]
    }

    private static func query(_ account: String) -> [String: Any] {
        var query = service
        query[kSecAttrAccount as String] = account
        return query
    }

    static func load() throws -> [(id: UUID, credential: Credential)] {
        // Enumerate metadata only. Never mistake an unreadable password for
        // an empty list or let a partial restore change the active destination.
        var search = service
        search[kSecMatchLimit as String] = kSecMatchLimitAll
        search[kSecReturnAttributes as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(search as CFDictionary, &result)
        if status == errSecItemNotFound { return [] }
        guard status == errSecSuccess, let entries = result as? [[String: Any]] else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }

        var pairings: [(id: UUID, credential: Credential)] = []
        for entry in entries {
            guard let account = entry[kSecAttrAccount as String] as? String else { throw CocoaError(.coderReadCorrupt) }
            let id = UUID(uuidString: account)
            guard id != nil || account == legacyAccount else { continue }
            var read = query(account)
            read[kSecReturnData as String] = true
            var item: CFTypeRef?
            let status = SecItemCopyMatching(read as CFDictionary, &item)
            guard status == errSecSuccess, let data = item as? Data else {
                throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
            }
            var credential = try JSONDecoder().decode(Self.self, from: data)
            if let id = id ?? credential.legacyID {
                pairings.append((id, credential))
            } else {
                let id = UUID()
                credential.legacyID = id
                guard credential.update(id: id) else { throw CocoaError(.fileWriteUnknown) }
                pairings.append((id, credential))
            }
        }
        return pairings
    }

    func save(id: UUID) -> Bool {
        guard let data = try? JSONEncoder().encode(self) else { return false }
        var query = Self.query(id.uuidString)
        query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        query[kSecValueData as String] = data
        return SecItemAdd(query as CFDictionary, nil) == errSecSuccess
    }

    func update(id: UUID) -> Bool {
        guard let data = try? JSONEncoder().encode(self) else { return false }
        let query = Self.query(legacyID == nil ? id.uuidString : Self.legacyAccount)
        let changes = [kSecValueData as String: data]
        return SecItemUpdate(query as CFDictionary, changes as CFDictionary) == errSecSuccess
    }

    func delete(id: UUID) -> Bool {
        let query = Self.query(legacyID == nil ? id.uuidString : Self.legacyAccount)
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}
