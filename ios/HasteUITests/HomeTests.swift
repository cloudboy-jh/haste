import XCTest

@MainActor
final class HomeTests: XCTestCase {
    func testVoicePreferencePersistsButShortcutsAndSuggestionsRunImmediately() throws {
        let app = XCUIApplication()
        app.launch()
        try XCTSkipIf(app.buttons["startPairing"].waitForExistence(timeout: 2), "Requires a paired Mac")

        func openSettings() -> XCUIElement {
            let settings = app.buttons["voiceSettings"]
            XCTAssertTrue(settings.waitForExistence(timeout: 5))
            settings.tap()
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
        defer {
            if app.state != .runningForeground { app.activate() }
            let current = app.switches["reviewBeforeSending"].firstMatch
            if !current.exists { _ = openSettings() }
            if current.value as? String != initial { flip(current, expecting: initial) }
            app.buttons["doneVoiceSettings"].tap()
        }
        flip(toggle, expecting: changed)
        app.terminate()
        app.launch()
        let restored = openSettings()
        XCTAssertEqual(restored.value as? String, changed)
        if changed == "0" { flip(restored, expecting: "1") }
        app.buttons["doneVoiceSettings"].tap()

        let connection = app.staticTexts["connection"]
        try XCTSkipUnless(connection.wait(for: \.label, toEqual: "Connected", timeout: 5), "Requires a connected Mac")
        let discover = app.buttons["shortcut-discover"]
        XCTAssertTrue(discover.waitForExistence(timeout: 3))
        discover.tap()
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        let status = app.staticTexts["status"]
        XCTAssertTrue(status.wait(for: \.label, toEqual: "Discover", timeout: 5))
        XCTAssertFalse(draft.exists)
        let example = app.buttons["example-0"]
        guard example.waitForExistence(timeout: 3), example.label == "Can you hear me?" else {
            return XCTFail("Expected a harmless microphone check before tapping any suggestion")
        }
        example.tap()
        XCTAssertTrue(status.waitForNonExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["result"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["dismissResult"].exists)
        XCTAssertFalse(app.buttons["send"].exists)
        XCTAssertFalse(draft.exists)
    }

    func testDictateUsesTheRequestComposerAndCancelRestoresVoiceControl() throws {
        let app = XCUIApplication()
        app.launch()
        try XCTSkipIf(app.buttons["startPairing"].waitForExistence(timeout: 2), "Requires a paired Mac")
        let mic = app.buttons["speak"]
        let keyboard = app.buttons["keyboard"]
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertTrue(mic.isEnabled)
        keyboard.tap()
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        draft.tap()
        draft.typeText("Dictate:")
        let hint = app.descendants(matching: .any)["dictationHint"].firstMatch
        XCTAssertTrue(hint.waitForExistence(timeout: 3))
        XCTAssertTrue(hint.label.contains("Add the words"))
        XCTAssertFalse(app.buttons["send"].isEnabled)
        draft.typeText(" Open Spotify")
        XCTAssertTrue(draft.value as? String == "Dictate: Open Spotify")
        XCTAssertTrue(hint.exists)
        XCTAssertFalse(hint.label.contains("Add the words"))
        if app.staticTexts["connection"].label != "Connected" || hint.label.contains("Settings → iPhone") {
            XCTAssertFalse(app.buttons["send"].isEnabled)
        }
        XCTAssertFalse(app.staticTexts["request"].exists)
        app.buttons["cancel"].tap()
        XCTAssertTrue(hint.waitForNonExistence(timeout: 3))
        XCTAssertTrue(keyboard.waitForExistence(timeout: 3))
        XCTAssertTrue(mic.isEnabled)
        XCTAssertFalse(app.buttons["send"].exists)
    }

    func testTypedCommandsNeedPairingAndExplicitSend() throws {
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
        draft.typeText("Can you hear me?")
        XCTAssertEqual(draft.value as? String, "Can you hear me?")
        XCTAssertFalse(app.descendants(matching: .any)["dictationHint"].firstMatch.exists)
        XCTAssertFalse(app.buttons["shortcut-discover"].exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
        XCTAssertTrue(app.buttons["cancel"].isHittable)
        app.buttons["cancel"].tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 3))
        XCTAssertFalse(send.exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }
}
