import XCTest

@MainActor
final class HomeTests: XCTestCase {
    func testVoicePreferencePersistsWithoutBypassingShortcutReview() throws {
        let app = XCUIApplication()
        app.launch()
        try XCTSkipIf(app.buttons["startPairing"].waitForExistence(timeout: 2), "Requires a paired Mac")

        func openSettings() -> XCUIElement {
            let menu = app.buttons["deviceMenu"]
            XCTAssertTrue(menu.waitForExistence(timeout: 5))
            menu.tap()
            app.buttons["voiceSettings"].tap()
            let toggle = app.switches["reviewBeforeSending"].firstMatch
            XCTAssertTrue(toggle.waitForExistence(timeout: 3))
            return toggle
        }

        func flip(_ toggle: XCUIElement, expecting value: String) {
            toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
            let predicate = NSPredicate(format: "value == %@", value)
            wait(for: [XCTNSPredicateExpectation(predicate: predicate, object: toggle)], timeout: 3)
        }

        let toggle = openSettings()
        let initial = try XCTUnwrap(toggle.value as? String)
        let changed = initial == "1" ? "0" : "1"
        do {
            defer {
                if app.state != .runningForeground { app.activate() }
                let current = app.switches["reviewBeforeSending"].firstMatch
                if !current.exists { _ = openSettings() }
                if current.value as? String == changed { flip(current, expecting: initial) }
                app.buttons["doneVoiceSettings"].tap()
            }
            flip(toggle, expecting: changed)
            app.terminate()
            app.launch()
            XCTAssertEqual(openSettings().value as? String, changed)
        }

        let connection = app.staticTexts["connection"]
        try XCTSkipUnless(connection.wait(for: \.label, toEqual: "Connected", timeout: 5), "Requires a connected Mac")
        let discover = app.buttons["shortcut-discover"]
        XCTAssertTrue(discover.waitForExistence(timeout: 3))
        discover.tap()
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        XCTAssertEqual(draft.value as? String, "What can you do?")
        XCTAssertFalse(app.staticTexts["request"].exists)
        app.buttons["cancel"].tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testCommandsNeedPairingAndExplicitSend() throws {
        let app = XCUIApplication()
        app.launch()
        let send = app.buttons["send"]
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        if app.buttons["startPairing"].waitForExistence(timeout: 2) {
            XCTAssertFalse(send.exists)
            XCTAssertFalse(draft.exists)
            XCTAssertTrue(app.buttons["testMicrophone"].isHittable)
            return
        }
        let keyboard = app.buttons["keyboard"]
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertFalse(draft.exists)
        XCTAssertFalse(send.exists)
        keyboard.tap()
        XCTAssertTrue(draft.waitForExistence(timeout: 5))
        XCTAssertFalse(send.isEnabled)
        draft.tap()
        draft.typeText("Open one new tab in Brave")
        XCTAssertFalse(app.staticTexts["request"].exists)
        XCTAssertTrue(app.buttons["cancel"].isHittable)
        app.buttons["cancel"].tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 3))
        XCTAssertFalse(send.exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }
}
