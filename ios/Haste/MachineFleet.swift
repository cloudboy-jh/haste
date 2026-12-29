import Combine
import UIKit

// A Remote owns one credential and stream for its entire lifetime. Selection is
// only the destination for new requests; activity always returns to its owner.
@MainActor
final class MachineFleet: ObservableObject {
    @Published private(set) var machines: [Remote]
    @Published private(set) var selected: Remote
    @Published private(set) var adding: Remote?
    private(set) var keychainUnavailable: Bool
    var onMachinesChanged: (([Remote]) -> Void)?
    let reviewRouter = ReviewRouter()

    private static let selectionKey = "selectedPairing"
    private var active = false
    private var observations: [AnyCancellable] = []
    private var unlock: AnyCancellable?
    #if DEBUG
    let previewing: Bool
    #endif

    init() {
        let initial = Self.restore()
        machines = initial.machines
        selected = initial.selected
        keychainUnavailable = initial.locked
        #if DEBUG
        previewing = initial.selected.previewMode
        #endif
        observeMachines()
        PlanTap.install(on: self)
        if keychainUnavailable {
            unlock = NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)
                .sink { [weak self] _ in self?.retryKeychain() }
        }
    }

    private static func restore() -> (machines: [Remote], selected: Remote, locked: Bool) {
        do {
            let saved = try Remote.restorePairings()
            guard let first = saved.first else {
                let empty = Remote()
                return ([empty], empty, false)
            }
            let last = UserDefaults.standard.string(forKey: selectionKey)
            let destination = saved.first { $0.pairingID.uuidString == last } ?? first
            return (saved, destination, false)
        } catch {
            let locked = Remote(notice: "Couldn’t read pairings from Keychain. Unlock your iPhone and try again.")
            return ([locked], locked, true)
        }
    }

    // A cold launch for a notification may precede the first unlock. Keep the
    // existing selection and all pairings untouched until every item is readable.
    private func restoreAfterUnlock() {
        let restored = Self.restore()
        guard !restored.locked else { return }
        unlock = nil
        keychainUnavailable = false
        selected.fleet = nil
        machines = restored.machines
        selected = restored.selected
        observeMachines()
    }

    func retryKeychain(startDiscovery: Bool = false) {
        guard keychainUnavailable else { return }
        restoreAfterUnlock()
        guard !keychainUnavailable else { return }
        if active { setActive(true, preservingRecording: false) }
        if startDiscovery, !selected.paired { selected.start() }
    }

    private func observeMachines() {
        observations = machines.map { remote in
            remote.fleet = self
            return remote.objectWillChange.sink { [weak self] in self?.objectWillChange.send() }
        }
        onMachinesChanged?(machines)
    }

    private func rememberSelection() {
        #if DEBUG
        if previewing { return }
        #endif
        UserDefaults.standard.set(selected.paired ? selected.pairingID.uuidString : nil, forKey: Self.selectionKey)
    }

    func select(_ remote: Remote) {
        guard remote !== selected, remote.paired, machines.contains(where: { $0 === remote }) else { return }
        selected.stopReading()
        selected.closeSpeakers()
        selected.clearProfile()
        selected.discardPreparation()
        selected = remote
        rememberSelection()
    }

    func owner(of ref: WorkRef) -> Remote? {
        guard let id = ref.pairingID else { return nil }
        return machines.first { $0.pairingID == id && $0.paired }
    }

    func addMachine() {
        #if DEBUG
        if previewing { return }
        #endif
        guard selected.paired, adding == nil else { return }
        let candidate = Remote()
        candidate.fleet = self
        candidate.setActive(active, preservingRecording: false)
        adding = candidate
    }

    func cancelPairing() {
        guard let adding else { return }
        adding.cancelPairing()
        adding.fleet = nil
        self.adding = nil
    }

    func didPair(_ remote: Remote) {
        if remote === adding {
            adding = nil
            if selected.paired {
                machines.append(remote)
            } else {
                // The previous last Mac was removed while this sheet was open.
                selected.fleet = nil
                machines = [remote]
                selected = remote
            }
        }
        rememberSelection()
        observeMachines()
    }

    func didForget(_ remote: Remote) {
        guard let index = machines.firstIndex(where: { $0 === remote }) else { return }
        remote.fleet = nil
        if machines.count == 1 {
            // A subsequent pairing must never inherit the old ID or its tasks.
            let empty = Remote(notice: remote.notice)
            machines = [empty]
            selected = empty
        } else {
            machines.remove(at: index)
            if selected === remote { selected = machines[0] }
        }
        rememberSelection()
        observeMachines()
        if active, !selected.paired { selected.setActive(true, preservingRecording: false) }
    }

    func setActive(_ active: Bool, preservingRecording: Bool) {
        if active, keychainUnavailable { restoreAfterUnlock() }
        self.active = active
        if !active { reviewRouter.suspend() }
        for remote in machines {
            remote.setActive(active, preservingRecording: preservingRecording && remote === selected)
        }
        adding?.setActive(active, preservingRecording: false)
        if active { reviewRouter.check() }
    }

    func enteredBackground() {
        for remote in machines { remote.enteredBackground() }
        adding?.enteredBackground()
    }
}
