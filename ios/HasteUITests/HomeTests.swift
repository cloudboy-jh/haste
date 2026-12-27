import XCTest

@MainActor
final class HomeTests: XCTestCase {
    private func navigate(_ id: String, in app: XCUIApplication) {
        let button = app.buttons[id]
        if !button.exists {
            if app.buttons["backToActivity"].exists { app.buttons["backToActivity"].tap() }
            if id == "keyboard" {
                app.buttons["machines"].tap()
            } else if !button.exists {
                app.buttons["navigation"].tap()
            }
        }
        XCTAssertTrue(button.waitForExistence(timeout: 3))
        button.tap()
    }

    #if DEBUG && targetEnvironment(simulator)
    func testLiveHomeOpensSwipedItemAndHistoryRoutesToItsOwnResult() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-dockPlacement", "Automatic"]
        app.launch()
        let first = app.buttons["homeWork-restore"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.isHittable)
        XCTAssertGreaterThanOrEqual(first.frame.minY, mic.frame.maxY)
        let send = app.buttons["sendAnswer"]
        XCTAssertTrue(send.isHittable)
        XCTAssertFalse(send.isEnabled)
        let choice = app.buttons["choice-1"]
        choice.tap()
        XCTAssertTrue(choice.isSelected)
        XCTAssertTrue(send.isEnabled)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let home = app.buttons["home"]
        let machines = app.buttons["machines"]
        if let hinge = XCUIDevice.shared.hinge {
            let initial = hinge.angle
            defer { hinge.angle = initial }
            hinge.angle = 0
            XCTAssertTrue(app.buttons["otherActivity"].waitForNonExistence(timeout: 5))
            XCTAssertEqual(home.frame.midX, machines.frame.midX, accuracy: 2)
            XCTAssertGreaterThan(home.frame.minX, first.frame.maxX)
            capture("Closed decision")
            hinge.angle = .pi
            XCTAssertTrue(app.buttons["otherActivity"].waitForExistence(timeout: 5))
            XCTAssertEqual(home.frame.midY, machines.frame.midY, accuracy: 2)
            XCTAssertTrue(choice.isSelected)
            XCTAssertTrue(send.isHittable)
            capture("Unfolded decision")
            hinge.angle = 0
            XCTAssertTrue(app.buttons["otherActivity"].waitForNonExistence(timeout: 5))
            XCTAssertTrue(choice.isSelected)
            XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        } else {
            XCTAssertEqual(home.frame.midY, machines.frame.midY, accuracy: 2)
        }
        capture("Home tasks")
        first.swipeLeft()
        let second = app.buttons["homeWork-voice"]
        XCTAssertTrue(second.wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertTrue(second.label.contains("18 tests passed"), second.label)
        XCTAssertTrue(second.label.contains("Shortcut bindings"), second.label)
        XCTAssertFalse(send.exists && send.isHittable)
        capture("Workers")
        if let hinge = XCUIDevice.shared.hinge {
            let original = hinge.angle
            defer { hinge.angle = original }
            hinge.angle = .pi
            XCTAssertTrue(app.buttons["otherActivity"].waitForExistence(timeout: 5))
            XCTAssertTrue(app.buttons["other-restore"].waitForExistence(timeout: 3))
            XCTAssertFalse(app.buttons["other-voice"].exists)
            XCTAssertTrue(second.isHittable)
            XCTAssertTrue(mic.isHittable)
            capture("Unfolded Home tasks")
            hinge.angle = 0
            XCTAssertTrue(app.buttons["otherActivity"].waitForNonExistence(timeout: 5))
            XCTAssertTrue(second.isHittable)
            capture("Closed Home tasks")
        }
        second.tap()
        XCTAssertTrue(app.staticTexts["Voice shortcuts"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
        XCTAssertFalse(app.buttons["followUp"].exists)
        app.buttons["backToActivity"].tap()
        let activity = app.buttons["activity"]
        XCTAssertTrue(activity.waitForExistence(timeout: 3))
        XCTAssertTrue(activity.isSelected)
        XCTAssertEqual(activity.value as? String, "Needs you: 1")
        navigate("history", in: app)
        let result = app.buttons["history-layout"]
        XCTAssertTrue(result.waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["history-idle"].exists)
        XCTAssertFalse(app.buttons["history-voice"].exists)
        result.tap()
        XCTAssertTrue(app.buttons["followUp"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        navigate("home", in: app)
        if second.exists && second.isHittable { second.swipeRight() }
        XCTAssertTrue(first.wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertFalse(send.isEnabled)
        choice.tap()
        send.tap()
        XCTAssertTrue(app.staticTexts["workReceipt"].wait(for: \.label, toEqual: "Preview · Reply accepted.", timeout: 4))
        XCTAssertFalse(send.exists)
    }

    func testChangingDockPlacementKeepsHomeAndTheRemoteReachable() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity"]
        app.launch()
        let machines = app.buttons["machines"]
        let home = app.buttons["home"]
        XCTAssertTrue(home.waitForExistence(timeout: 5))
        func changePlacement(to next: String) {
            navigate("voiceSettings", in: app)
            let picker = app.segmentedControls["dockPlacement"]
            if !picker.isHittable {
                // On open Duo the Home scroll views are also on screen.
                let settings = app.scrollViews.containing(.segmentedControl, identifier: "dockPlacement").firstMatch
                let start = settings.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.82))
                let end = settings.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.23))
                start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.2)
            }
            XCTAssertTrue(picker.wait(for: \.isHittable, toEqual: true, timeout: 3))
            let option = picker.buttons[next]
            option.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = "Navigation \(next)"
            shot.lifetime = .keepAlways
            add(shot)
            XCTAssertTrue(option.wait(for: \.isSelected, toEqual: true, timeout: 3))
            app.buttons["doneVoiceSettings"].tap()
            XCTAssertTrue(picker.waitForNonExistence(timeout: 3))
            XCTAssertTrue(home.wait(for: \.isHittable, toEqual: true, timeout: 3))
        }
        changePlacement(to: "Side")
        XCTAssertEqual(home.frame.midX, machines.frame.midX, accuracy: 2)
        machines.tap()
        XCTAssertTrue(app.buttons["openMachines"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["keyboard"].isHittable)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Moved remote"
        shot.lifetime = .keepAlways
        add(shot)
        machines.tap()
        changePlacement(to: "Bottom")
        XCTAssertEqual(home.frame.midY, machines.frame.midY, accuracy: 2)
        changePlacement(to: "Automatic")
        XCTAssertTrue(app.buttons["homeWork-restore"].isHittable)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testActivityUpdatesCannotReplaceHomeDraftAcrossFolds() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-activityAlerts", "YES"]
        app.launch()
        let card = app.buttons["homeWork-restore"]
        XCTAssertTrue(card.waitForExistence(timeout: 5))
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        navigate("keyboard", in: app)
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        draft.tap()
        draft.typeText("Keep this unsent")
        XCTAssertFalse(card.exists)
        app.buttons["previewMenu"].tap()
        app.buttons["Work finished"].tap()
        XCTAssertFalse(app.buttons["workAlert"].exists)
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(app.buttons["otherActivity"].waitForExistence(timeout: 5))
            XCTAssertFalse(app.buttons["otherActivity"].isEnabled)
            XCTAssertEqual(draft.value as? String, "Keep this unsent")
            hinge.angle = 0
            XCTAssertTrue(app.buttons["otherActivity"].waitForNonExistence(timeout: 5))
        }
        XCTAssertFalse(app.buttons["navigation"].exists)
        XCTAssertFalse(app.buttons["activity"].exists)
        XCTAssertEqual(draft.value as? String, "Keep this unsent")
        XCTAssertFalse(app.staticTexts["request"].exists)
        app.buttons["cancel"].tap()
        XCTAssertTrue(card.waitForExistence(timeout: 3))
        navigate("history", in: app)
        XCTAssertTrue(app.buttons["history-voice"].waitForExistence(timeout: 3))
    }

    func testPreviewKeepsSpeechWhenSwitchingToCommandAndFolding() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-showLiveWords", "YES", "-reviewBeforeSending", "YES"]
        app.launch()
        let menu = app.buttons["previewMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        let hinge = XCUIDevice.shared.hinge
        let originalAngle = hinge?.angle
        defer { if let originalAngle { hinge?.angle = originalAngle } }
        let otherActivity = app.buttons["otherActivity"]
        if let hinge {
            hinge.angle = 0
            XCTAssertTrue(otherActivity.waitForNonExistence(timeout: 5))
        }
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.isHittable)
        XCTAssertTrue(mic.label.contains("dictate"))
        capture("Home")
        menu.tap()
        app.buttons["Listening"].tap()
        let dictating = NSPredicate(format: "label BEGINSWITH 'Dictating' AND value != nil AND value != ''")
        wait(for: [XCTNSPredicateExpectation(predicate: dictating, object: mic)], timeout: 5)
        let firstWords = try XCTUnwrap(mic.value as? String)
        XCTAssertFalse(firstWords.isEmpty)
        capture("Dictation")
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(otherActivity.waitForExistence(timeout: 5))
            XCTAssertTrue(mic.label.hasPrefix("Dictating"))
            capture("Unfolded dictation")
        }
        mic.swipeRight()
        XCTAssertTrue(mic.label.hasPrefix("Command"))
        XCTAssertTrue((mic.value as? String ?? "").isEmpty)
        capture("Command")
        if let hinge {
            hinge.angle = 0
            XCTAssertTrue(otherActivity.waitForNonExistence(timeout: 5))
            XCTAssertTrue(mic.label.hasPrefix("Command"))
        }
        mic.tap()
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 4))
        XCTAssertTrue(try XCTUnwrap(draft.value as? String).hasPrefix(firstWords))
        XCTAssertFalse(app.descendants(matching: .any)["dictationHint"].firstMatch.exists)
        XCTAssertTrue(app.buttons["send"].isEnabled)
        app.buttons["cancel"].tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["result"].exists)

        if let hinge {
            menu.tap()
            app.buttons["Running"].tap()
            let request = app.staticTexts["request"]
            XCTAssertTrue(request.waitForExistence(timeout: 4))
            let original = request.label
            hinge.angle = .pi
            XCTAssertTrue(otherActivity.waitForExistence(timeout: 5))
            XCTAssertEqual(request.label, original)
            hinge.angle = 0
            XCTAssertTrue(otherActivity.waitForNonExistence(timeout: 5))
            XCTAssertEqual(request.label, original)
            XCTAssertFalse(mic.isEnabled)
        }
    }

    func testUnconfirmedDictationStaysOutOfComposerAndRequiresExplicitInsertion() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired", "-reviewBeforeSending", "NO", "-showLiveWords", "YES"]
        app.launch()
        let menu = app.buttons["previewMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        menu.tap()
        app.buttons["No Mac field"].tap()
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.label.hasPrefix("Review needed"))
        mic.tap()
        let words = app.staticTexts["unsentDictation"]
        XCTAssertTrue(words.waitForExistence(timeout: 3))
        let original = words.label
        XCTAssertTrue(original.hasPrefix("I looked over"))
        XCTAssertFalse(app.descendants(matching: .any)["draft"].firstMatch.exists)
        XCTAssertFalse(app.buttons["send"].exists)
        let insert = app.buttons["insertDictation"]
        XCTAssertFalse(insert.exists)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Unsent dictation"
        shot.lifetime = .keepAlways
        add(shot)
        app.buttons["checkMacField"].tap()
        XCTAssertTrue(insert.waitForExistence(timeout: 3))
        XCTAssertEqual(words.label, original)
        XCTAssertFalse(app.staticTexts["result"].exists)
        insert.tap()
        XCTAssertTrue(app.staticTexts["result"].wait(for: \.label, toEqual: "Preview · Text inserted.", timeout: 5))
        XCTAssertFalse(words.exists)
        XCTAssertEqual(app.staticTexts["insertedText"].label, original)
        XCTAssertTrue(app.buttons["copyDictation"].isHittable)
        let inserted = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        inserted.name = "Dictation result"
        inserted.lifetime = .keepAlways
        add(inserted)
    }

    func testHiddenWordsDoNotDisableDictationOrSurviveCancellation() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired", "-showLiveWords", "NO", "-reviewBeforeSending", "NO"]
        app.launch()
        let menu = app.buttons["previewMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        navigate("voiceSettings", in: app)
        let words = app.switches["showLiveWords"].firstMatch
        XCTAssertTrue(words.waitForExistence(timeout: 3))
        XCTAssertEqual(words.value as? String, "0")
        app.buttons["doneVoiceSettings"].tap()
        let mic = app.buttons["speak"]
        for cancel in [true, false] {
            menu.tap()
            app.buttons["Listening"].tap()
            XCTAssertTrue(app.buttons["cancel"].waitForExistence(timeout: 3))
            XCTAssertTrue(mic.label.hasPrefix("Dictating"))
            XCTAssertTrue((mic.value as? String ?? "").isEmpty)
            if cancel {
                mic.swipeUp()
                XCTAssertTrue(app.buttons["cancel"].waitForNonExistence(timeout: 3))
                XCTAssertFalse(app.buttons["send"].exists)
                XCTAssertFalse(app.staticTexts["result"].exists)
            } else {
                mic.tap()
                XCTAssertTrue(app.staticTexts["result"].wait(for: \.label, toEqual: "Preview · Text inserted.", timeout: 5))
                XCTAssertFalse(app.staticTexts["insertedText"].exists)
                XCTAssertFalse(app.buttons["copyDictation"].exists)
            }
        }
    }
    #endif

    func testVoicePreferencePersistsButShortcutsAndSuggestionsRunImmediately() throws {
        let app = XCUIApplication()
        app.launch()
        try XCTSkipIf(app.buttons["startPairing"].waitForExistence(timeout: 2), "Requires a paired Mac")

        func openSettings() -> XCUIElement {
            XCTAssertTrue(app.buttons["machines"].waitForExistence(timeout: 5))
            navigate("voiceSettings", in: app)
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
        navigate("discover", in: app)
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
        XCTAssertTrue(mic.waitForExistence(timeout: 5))
        XCTAssertTrue(mic.isEnabled)
        navigate("keyboard", in: app)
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
        XCTAssertTrue(app.buttons["machines"].waitForExistence(timeout: 3))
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
        XCTAssertTrue(app.buttons["machines"].waitForExistence(timeout: 5))
        XCTAssertFalse(draft.exists)
        XCTAssertFalse(send.exists)
        navigate("keyboard", in: app)
        XCTAssertTrue(draft.waitForExistence(timeout: 5))
        XCTAssertFalse(send.isEnabled)
        draft.tap()
        draft.typeText("Can you hear me?")
        XCTAssertEqual(draft.value as? String, "Can you hear me?")
        XCTAssertFalse(app.descendants(matching: .any)["dictationHint"].firstMatch.exists)
        XCTAssertFalse(keyboard.exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
        XCTAssertTrue(app.buttons["cancel"].isHittable)
        app.buttons["cancel"].tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 3))
        XCTAssertFalse(send.exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }
}
