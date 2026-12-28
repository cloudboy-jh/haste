import Foundation

let braveCommand = "Open one new tab in Brave"

// A Mac that only advertises browser access may not have Haste Tabs at all.
enum BraveTabs: String {
    case unsupported, checking, disabled, restricted, locked, notPaired, offline, ready

    init(status: String?) {
        guard let status else { self = .unsupported; return }
        self = Self(rawValue: status) ?? .offline
    }

    var label: String {
        switch self {
        case .unsupported: "Update Mac app"
        case .checking: "Checking…"
        case .disabled: "Brave not connected"
        case .restricted: "Restricted"
        case .locked: "Mac locked"
        case .notPaired: "Not set up"
        case .offline: "Unavailable"
        case .ready: "Ready"
        }
    }

    var help: String {
        switch self {
        case .unsupported:
            "Update Haste on your Mac to check background tab availability, then reconnect."
        case .checking:
            "Checking Haste Tabs on your Mac."
        case .disabled:
            "On your Mac, choose Brave in Haste → Settings → Devices → Browser and click Connect. For background tabs, set up Haste Tabs under Advanced."
        case .restricted:
            "Your Mac’s exclusions or approval policy prevent this shortcut. Review them in Haste settings on your Mac."
        case .locked:
            "Unlock your Mac to use background tabs."
        case .notPaired, .offline:
            "On your Mac, open Haste → Settings → Devices → Browser → Advanced → Background tabs. Choose Show to set up Haste Tabs, or reload it in one Brave profile."
        case .ready:
            "The shortcut opens one blank tab without switching to it. Keep one normal Brave window open on your Mac."
        }
    }
}

struct Discovery {
    private(set) var phrases: [String]
    private(set) var groups: [String]

    init(phrases: [String], groups: [String], tabs: BraveTabs) {
        self.phrases = phrases
        self.groups = groups.count == phrases.count ? groups : []
        updateTabs(tabs)
    }

    // Old Macs offer this example based on settings alone. Keep Discover in
    // sync even while it is open, without sending the command again.
    mutating func updateTabs(_ tabs: BraveTabs) {
        let grouped = groups.count == phrases.count
        if tabs == .ready {
            if !phrases.contains(braveCommand) {
                phrases.append(braveCommand)
                if grouped { groups.append("Browser") }
            }
        } else {
            for index in phrases.indices.reversed() where phrases[index] == braveCommand {
                phrases.remove(at: index)
                if grouped { groups.remove(at: index) }
            }
        }
    }
}
