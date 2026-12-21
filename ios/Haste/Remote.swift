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

struct ResultCard: Codable {
    let type: String
    var target: String?
    var muted: Bool?
}

struct Track: Codable, Equatable {
    let player, title, artist: String
    let playing: Bool
    let artID: String?
    var artwork: Data?
    let artworkURL: String?
}

@MainActor
final class Remote: ObservableObject {
    @Published private(set) var computers: [String] = []
    @Published private(set) var computer: String?
    @Published private(set) var discovering = false
    @Published private(set) var paired = false
    @Published private(set) var connected = false
    @Published private(set) var pairingCode: String?
    @Published private(set) var confirming = false
    @Published private(set) var notice: String?
    @Published private(set) var busy = false
    @Published private(set) var request: String?
    @Published private(set) var status: String?
    @Published private(set) var result: String?
    @Published private(set) var expanded = false
    @Published private(set) var intelligence = false
    @Published private(set) var examples: [String] = []
    @Published private(set) var groups: [String] = []
    @Published private(set) var card: ResultCard?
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

    private var credential: Credential?
    private var keychainUnavailable = false
    private var browser: NWBrowser?
    private var endpoints: [String: NWEndpoint] = [:]
    private var connection: NWConnection?
    private var peer: Peer?
    private var input = Data()
    private var timer: Task<Void, Never>?
    private var forgetting = false
    private var pendingID: UUID?
    private var polls = 0

    init() {
        restorePairing()
    }

    private func restorePairing() {
        do {
            credential = try Credential.load()
            computer = credential?.name
            paired = credential != nil
            keychainUnavailable = false
        } catch {
            keychainUnavailable = true
            notice = "Couldn’t read the pairing from Keychain. Unlock your iPhone and try again."
        }
    }

    func setActive(_ active: Bool) {
        self.active = active
        if active {
            if paired { start() }
            refresh()
        } else {
            refreshTimer?.cancel()
            discardRefresh = refreshing
            clearInventory()
        }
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
        if visible {
            visiblePlayers[player, default: 0] += 1
            if visiblePlayers[player] == 1 { refresh() }
        } else if let count = visiblePlayers[player], count > 1 {
            visiblePlayers[player] = count - 1
        } else {
            visiblePlayers[player] = nil
            tracks[player] = nil
        }
    }

    // Inventory and command responses can interleave. Never reset the command
    // deadline, queue multiple captures or send a command from a refresh.
    func refresh() {
        guard active, connected, expanded else { return }
        refreshTimer?.cancel()
        if !refreshing {
            var query = Frame(type: "snapshot")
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
            refresh()
            return
        }
        guard active else { return }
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

    // Called on activation as well as by the discovery button. Never replace a live session.
    func start() {
        guard connection == nil, browser == nil else { return }
        if keychainUnavailable {
            restorePairing()
            guard !keychainUnavailable else { return }
        }
        let browser = NWBrowser(for: .bonjour(type: "_haste._tcp", domain: "local."), using: .tcp)
        self.browser = browser
        discovering = true
        browser.stateUpdateHandler = { [weak self, weak browser] state in
            MainActor.assumeIsolated {
                guard let self, let browser, self.browser === browser else { return }
                switch state {
                case .waiting, .failed:
                    self.notice = "Check Wi-Fi and allow Local Network access in Settings → Apps → Haste."
                    if case .failed = state { self.stopDiscovery() }
                case .ready:
                    self.notice = self.paired ? "Looking for this Mac on the local network…" : nil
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
    }

    private func stopDiscovery() {
        browser?.cancel()
        browser = nil
        discovering = false
        endpoints.removeAll()
        computers = []
    }

    func reconnect() {
        guard connection == nil else { return }
        stopDiscovery()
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
        guard !paired, !forgetting else { return }
        close()
        stopDiscovery()
        notice = nil
    }

    func forget() {
        guard paired, !forgetting else { return }
        if connected {
            requestRemoval()
        } else {
            removePairing("Forgot this Mac on iPhone. Also remove the phone in Haste → Settings → Devices on the Mac.")
        }
    }

    private func requestRemoval() {
        forgetting = true
        stopSnapshots()
        connected = false
        busy = true
        notice = "Removing this iPhone from the Mac…"
        write(Frame(type: "forget"), timeout: 5)
    }

    private func removePairing(_ message: String) {
        close()
        stopDiscovery()
        let interrupted = pendingID != nil
        pendingID = nil
        guard Credential.delete() else {
            notice = "Couldn’t remove the pairing from Keychain. Unlock your iPhone and try Forget again."
            return
        }
        credential = nil
        request = nil
        result = nil
        status = nil
        paired = false
        computer = nil
        notice = interrupted ? "\(message) The last request’s outcome is unknown. Check your Mac before sending again." : message
    }

    @discardableResult
    func send(_ text: String) -> Bool {
        guard connected, !busy, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        let id = UUID()
        let command = Frame(type: "command", id: id, text: text)
        guard let line = command.line else {
            notice = "This request is too long. Shorten it and try again."
            return false
        }
        notice = nil
        request = text
        examples = []
        groups = []
        card = nil
        status = "pending"
        result = "Waiting for the Mac…"
        busy = true
        pendingID = id
        polls = 0
        sendLine(line, timeout: 15)
        return true
    }

    // A timeout, reconnect or pending result can only query the original ID.
    private func lookup() {
        guard let pendingID, connected else { return }
        busy = true
        if status != "pending" {
            status = "pending"
            result = "Checking the outcome on the Mac…"
        }
        write(Frame(type: "lookup", id: pendingID))
    }

    private func connect(to endpoint: NWEndpoint) {
        stopDiscovery()
        notice = "Connecting securely…"
        let peer = Peer(expectedPin: credential?.pin)
        self.peer = peer
        let connection = NWConnection(to: endpoint, using: peer.parameters())
        self.connection = connection
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            MainActor.assumeIsolated {
                guard let self, let connection, self.connection === connection else { return }
                switch state {
                case .ready:
                    self.handshake()
                case .failed, .cancelled:
                    self.disconnected()
                case .waiting:
                    self.notice = "Waiting for the Mac. Check that both devices are on the same Wi-Fi."
                default: break
                }
            }
        }
        armTimeout(12)
        connection.start(queue: .main)
    }

    private func handshake() {
        guard peer?.pin != nil else {
            fail("Couldn’t verify the Mac’s identity. No credentials were sent.")
            return
        }
        if let credential {
            write(Frame(type: "auth", token: credential.token))
        } else if let nonce = peer?.nonce {
            let device = UIDevice.current
            let name = device.name.components(separatedBy: .controlCharacters).joined(separator: " ")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            write(Frame(type: "pair", name: name.isEmpty || name.utf8.count > 256 ? device.model : name,
                        model: Self.model, nonce: nonce))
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
                        self.fail("The Mac sent a response that was too long.")
                        return
                    }
                }
                if complete || error != nil { self.disconnected() }
                else { self.receive() }
            }
        }
    }

    private func handle(_ frame: Frame) {
        if frame.type == "error" {
            if frame.code == "unauthorized", paired {
                removePairing("This Mac no longer authorizes this iPhone. Pair again to reconnect.")
            } else {
                fail(frame.message ?? "The Mac couldn’t complete the request.")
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
                fail("The Mac didn’t return a valid pairing. Pair again.")
                return
            }
            let credential = Credential(name: name, pin: pin, token: token)
            guard credential.save() else {
                // The Mac has already authorized us. Don't strand a credential we can't use.
                pairingCode = nil
                confirming = false
                requestRemoval()
                return
            }
            self.credential = credential
            request = nil
            status = nil
            result = nil
            paired = true
            authenticated(frame)
        case "ready" where paired && !connected:
            authenticated(frame)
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
        case "result" where connected:
            guard let id = frame.id, id == pendingID, let status = frame.status, let message = frame.message,
                  ["verified", "blocked", "unknown", "pending"].contains(status) else {
                fail("The Mac returned an unexpected result. Reconnect to check the outcome.")
                return
            }
            timer?.cancel()
            let kind = status == "verified" ? frame.kind : nil
            self.status = kind ?? status
            result = message
            examples = kind == "discover" ? frame.examples ?? [] : []
            groups = kind == "discover" ? frame.groups ?? [] : []
            card = status == "verified" ? frame.card : nil
            // Keep checking through the Mac's five-minute approval and execution deadline.
            if status == "pending" && polls < 310 {
                polls += 1
                after(polls == 1 ? 0.15 : 1) { $0.lookup() }
            } else {
                if status == "pending" {
                    self.status = "unknown"
                    result = "The Mac hasn’t confirmed the outcome. Check your Mac before sending again."
                }
                pendingID = nil
                busy = false
                if status == "verified", kind == nil { refresh() }
            }
        default:
            fail("Unexpected response. Update Haste on both devices and reconnect.")
        }
    }

    private func authenticated(_ frame: Frame) {
        timer?.cancel()
        pairingCode = nil
        confirming = false
        expanded = frame.expanded == true
        intelligence = frame.intelligence == true
        connected = true
        notice = nil
        lookup()
        refresh()
    }

    private func write(_ frame: Frame, timeout: Int = 12) {
        guard let line = frame.line else {
            fail("Couldn’t prepare the request for the Mac.")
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
            fail("The Mac’s identity changed. Check the Mac before forgetting it and pairing again.")
        } else if connected {
            close()
            start()
        } else if !paired && confirming {
            fail("Pairing was interrupted. Check Devices on the Mac before pairing again.")
        } else if !paired {
            fail("Couldn’t pair. Open pairing in Haste → Settings → Devices on the Mac and try again.")
        } else {
            fail("Couldn’t connect. Check Wi-Fi and make sure sharing is enabled in Haste on the Mac.")
        }
    }

    private func fail(_ message: String) {
        if forgetting {
            if paired {
                removePairing("Forgot this Mac on iPhone. Check Devices on the Mac to finish removing the phone.")
            } else {
                close()
                notice = "Couldn’t save this pairing in Keychain. Remove the phone in Devices on the Mac, then pair again."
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
        expanded = false
        intelligence = false
        examples = []
        groups = []
        card = nil
        discardRefresh = false
        visiblePlayers.removeAll()
        clearInventory()
    }

    private func close() {
        stopSnapshots()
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
        busy = false
        if !paired { computer = nil }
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
    var expanded: Bool?
    var intelligence: Bool?
    var kind: String?
    var examples: [String]?
    var groups: [String]?
    var card: ResultCard?
    var icons: [Int]?
    var players: [String: String]?
    var pid: Int?
    var image: Data?
    var track: Track?
    var snapshot: MacSnapshot?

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

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "Haste.Remote",
         kSecAttrAccount as String: "paired-mac"]
    }

    static func load() throws -> Credential? {
        var query = Self.query
        query[kSecReturnData as String] = true
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }
        return try JSONDecoder().decode(Self.self, from: data)
    }

    func save() -> Bool {
        guard let data = try? JSONEncoder().encode(self) else { return false }
        var query = Self.query
        query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        query[kSecValueData as String] = data
        return SecItemAdd(query as CFDictionary, nil) == errSecSuccess
    }

    static func delete() -> Bool {
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}
