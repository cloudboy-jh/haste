import XCTest

final class BraveTabsTests: XCTestCase {
    func testUnconfirmedTabsNeverSurfaceLegacySuggestions() {
        for status in [nil, "checking", "disabled", "restricted", "locked", "notPaired", "offline", "connected"] {
            let tabs = BraveTabs(status: status)
            let discover = Discovery(phrases: [braveCommand, "Can you hear me?"], groups: [], tabs: tabs)
            XCTAssertEqual(discover.phrases, ["Can you hear me?"])
            XCTAssertTrue(discover.groups.isEmpty)
        }
    }

    func testLiveChangesKeepDiscoverGroupsAlignedAndOtherCommandsAvailable() {
        let other = ["Can you hear me?", "Ask Grok about Rust"]
        var discover = Discovery(phrases: [other[0], braveCommand, other[1]],
                                 groups: ["Voice", "Browser", "Chat"], tabs: .ready)
        discover.updateTabs(.offline)
        XCTAssertEqual(discover.phrases, other)
        XCTAssertEqual(discover.groups, ["Voice", "Chat"])
        discover.updateTabs(BraveTabs(status: "ready"))
        discover.updateTabs(.ready)
        XCTAssertEqual(discover.phrases, other + [braveCommand])
        XCTAssertEqual(discover.groups, ["Voice", "Chat", "Browser"])
    }
}
