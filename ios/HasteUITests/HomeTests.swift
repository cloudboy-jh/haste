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
    // Both screens expose the same buttons during a fold. Wait for the
    // window to rotate before measuring or tapping any of them.
    private func waitForLayout(_ app: XCUIApplication, unfolded: Bool) {
        let rotated = NSPredicate { element, _ in
            guard let window = element as? XCUIElement else { return false }
            let frame = window.frame
            return !frame.isEmpty && (frame.width > frame.height) == unfolded
        }
        wait(for: [XCTNSPredicateExpectation(predicate: rotated, object: app.windows.firstMatch)], timeout: 5)
    }

    func testHomeCentersDispatchWithTheDockAcrossFolds() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired", "-dockPlacement", "Automatic"]
        app.launch()
        let mic = app.buttons["speak"]
        let type = app.buttons["keyboard"]
        let home = app.buttons["home"]
        let more = app.buttons["navigation"]
        let decision = app.buttons["homeWork-restore"]
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }

        func check(unfolded: Bool, pending: Bool) {
            if hinge != nil { waitForLayout(app, unfolded: unfolded) }
            XCTAssertTrue(mic.wait(for: \.isHittable, toEqual: true, timeout: 5))
            let center = mic.frame.midX
            XCTAssertEqual(type.frame.midX, center, accuracy: 1)
            if hinge != nil {
                XCTAssertLessThan(mic.frame.maxX, home.frame.minX)
                XCTAssertEqual(home.frame.midX, more.frame.midX, accuracy: 1)
            } else {
                XCTAssertEqual(center, (home.frame.midX + more.frame.midX) / 2, accuracy: 1)
                XCTAssertEqual(center, app.windows.firstMatch.frame.midX, accuracy: 1)
            }
            XCTAssertEqual(decision.exists, pending)
            if pending {
                let carousel = app.scrollViews["homeCarousel"]
                XCTAssertEqual(carousel.frame.midX, center, accuracy: 1)
                XCTAssertEqual(decision.frame.midX, center, accuracy: 1)
                XCTAssertEqual(decision.frame.width, carousel.frame.width, accuracy: 1)
            }
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = "Home \(unfolded ? "open" : "compact") \(pending ? "review" : "idle")"
            shot.lifetime = .keepAlways
            add(shot)
        }

        if let hinge {
            hinge.angle = 0
            check(unfolded: false, pending: false)
            hinge.angle = .pi
        }
        check(unfolded: hinge != nil, pending: false)
        app.buttons["previewMenu"].tap()
        app.buttons["preview-Activity"].tap()
        XCTAssertTrue(decision.waitForExistence(timeout: 3))
        check(unfolded: hinge != nil, pending: true)
        if let hinge {
            hinge.angle = 0
            check(unfolded: false, pending: true)
        }
    }

    func testHomeReviewClosesWithoutAnsweringAndHistoryRoutesToItsOwnResult() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-dockPlacement", "Automatic"]
        app.launch()
        let first = app.buttons["homeWork-restore"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        let mic = app.buttons["speak"]
        XCTAssertEqual(mic.label, "Tap to start a task")
        XCTAssertTrue(app.buttons["keyboard"].isHittable)
        XCTAssertGreaterThanOrEqual(first.frame.minY, mic.frame.maxY)
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
        XCTAssertFalse(app.buttons["homeWork-voice"].isHittable)
        let home = app.buttons["home"]
        let machines = app.buttons["machines"]
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        if let hinge {
            hinge.angle = 0
            XCTAssertTrue(home.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertEqual(home.frame.midX, machines.frame.midX, accuracy: 2)
            XCTAssertGreaterThan(home.frame.minX, first.frame.maxX)
            hinge.angle = .pi
            XCTAssertTrue(first.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertEqual(home.frame.midX, machines.frame.midX, accuracy: 2)
            XCTAssertGreaterThan(home.frame.minX, first.frame.maxX)
            XCTAssertFalse(app.buttons["work-voice"].exists)
            XCTAssertFalse(app.buttons["sendAnswer"].exists)
        }
        first.tap()
        let send = app.buttons["sendAnswer"]
        XCTAssertTrue(send.waitForExistence(timeout: 3))
        XCTAssertFalse(send.isEnabled)
        app.buttons["choice-1"].tap()
        XCTAssertTrue(send.isEnabled)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        app.buttons["backToActivity"].tap()
        XCTAssertTrue(first.wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertTrue(home.isSelected)
        XCTAssertEqual(app.buttons["activity"].value as? String, "Needs you: 2")
        navigate("history", in: app)
        let result = app.buttons["history-layout"]
        XCTAssertTrue(result.waitForExistence(timeout: 3))
        XCTAssertFalse(app.descendants(matching: .any)["agentAnswer"].firstMatch.exists)
        XCTAssertFalse(app.buttons["history-idle"].exists)
        XCTAssertFalse(app.buttons["history-voice"].exists)
        result.tap()
        XCTAssertTrue(app.buttons["followUp"].waitForExistence(timeout: 3))
        let answer = app.descendants(matching: .any)["agentAnswer"].firstMatch
        XCTAssertTrue(answer.waitForExistence(timeout: 3))
        XCTAssertTrue(answer.label.hasPrefix("Sign-in now restores your last workspace."))
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        navigate("home", in: app)
        XCTAssertTrue(first.wait(for: \.isHittable, toEqual: true, timeout: 3))
        first.tap()
        XCTAssertTrue(send.waitForExistence(timeout: 3))
        XCTAssertFalse(send.isEnabled)
    }

    func testCarouselOpensAnotherMacWithoutChangingDispatch() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-fleet", "-preview-activity", "-dockPlacement", "Automatic"]
        app.launch()
        let shelf = app.scrollViews["homeCarousel"]
        XCTAssertTrue(shelf.waitForExistence(timeout: 5))
        let first = app.buttons["homeWork-restore"]
        XCTAssertTrue(first.isHittable)
        let target = app.buttons["computer"]
        XCTAssertTrue(target.label.contains("MacBook Pro"))
        shelf.swipeLeft()
        let tabs = app.buttons["homeWork-tabs"]
        XCTAssertTrue(tabs.wait(for: \.isHittable, toEqual: true, timeout: 3))
        app.buttons["nextHomeTask"].tap()
        let review = app.buttons["homeWork-review"]
        XCTAssertTrue(review.wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertTrue(review.label.contains("Mac Studio"))
        XCTAssertEqual(review.frame.midX, shelf.frame.midX, accuracy: 1)
        XCTAssertEqual(review.frame.width, shelf.frame.width, accuracy: 1)
        XCTAssertTrue(target.label.contains("MacBook Pro"))
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Across Macs"
        shot.lifetime = .keepAlways
        add(shot)
        review.tap()
        let task = app.scrollViews["workDetail"]
        XCTAssertTrue(task.staticTexts["Reading 12 files"].waitForExistence(timeout: 3))
        app.buttons["viewInActivity"].tap()
        XCTAssertTrue(app.buttons["backToActivity"].wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertTrue(task.staticTexts["Review phone approvals"].exists)
        app.buttons["backToActivity"].tap()
        let list = app.scrollViews["activityList"]
        XCTAssertTrue(list.buttons["work-review"].wait(for: \.isHittable, toEqual: true, timeout: 3))
        list.swipeDown()
        XCTAssertTrue(list.buttons["work-restore"].wait(for: \.isHittable, toEqual: true, timeout: 3))
        app.buttons["filterWork"].tap()
        app.buttons["Mac Studio"].tap()
        XCTAssertTrue(app.buttons["work-restore"].waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["work-render"].exists)
        app.buttons["home"].tap()
        XCTAssertTrue(target.label.contains("MacBook Pro"))
        target.tap()
        app.buttons["Mac Studio"].tap()
        XCTAssertTrue(target.wait(for: \.label, toEqual: "Mac Studio", timeout: 3))
    }

    func testCommandLinkOpensTheOwningMacWithoutRetargetingNewTasks() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-fleet"]
        // Live Activity locator for Mac Studio's running render in the fleet preview.
        let key = "cfa76d788ecedb51a285130af75334eee7d3518523a72c5c4dedf9492248bfc6"
        app.open(try XCTUnwrap(ReviewLink.command.url(key)))
        let detail = app.scrollViews["workDetail"]
        XCTAssertTrue(detail.staticTexts["Render product demo"].waitForExistence(timeout: 6))
        XCTAssertTrue(detail.staticTexts["Mac Studio"].exists)
        XCTAssertTrue(detail.staticTexts["Frame 86 of 120"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        app.buttons["backToActivity"].tap()
        app.buttons["home"].tap()
        XCTAssertEqual(app.buttons["computer"].label, "MacBook Pro")
    }

    func testSuggestionOpensUnsentDraft() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired"]
        app.launch()
        let action = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'suggest-'")).firstMatch
        XCTAssertTrue(action.waitForExistence(timeout: 5))
        let id = action.identifier
        action.tap()
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        XCTAssertEqual(draft.value as? String, TaskSuggestion(rawValue: String(id.dropFirst(8)))?.command)
        XCTAssertTrue(app.buttons["send"].isEnabled)
        XCTAssertFalse(app.staticTexts["request"].exists)
        app.buttons["cancel"].tap()
        XCTAssertTrue(action.waitForExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["result"].exists)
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
            XCTAssertTrue(draft.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertFalse(card.exists)
            XCTAssertEqual(draft.value as? String, "Keep this unsent")
            hinge.angle = 0
            XCTAssertTrue(draft.wait(for: \.isHittable, toEqual: true, timeout: 5))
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

    func testMultilineDraftSurvivesKeyboardDismissalWithoutSending() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired"]
        app.launch()
        navigate("keyboard", in: app)
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        let send = app.buttons["send"]
        XCTAssertFalse(send.isEnabled)
        draft.tap()
        let text = "Review the change.\nCheck both layouts."
        draft.typeText(text)
        XCTAssertEqual(draft.value as? String, text)
        XCTAssertTrue(send.isHittable)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Multiline task"
        shot.lifetime = .keepAlways
        add(shot)
        let toggle = app.buttons["draftKeyboard"]
        toggle.tap()
        XCTAssertTrue(toggle.wait(for: \.label, toEqual: "Edit draft", timeout: 3))
        XCTAssertEqual(draft.value as? String, text)
        XCTAssertFalse(app.staticTexts["request"].exists)
        toggle.tap()
        draft.typeText(" Report failures.")
        XCTAssertEqual(draft.value as? String, text + " Report failures.")
        app.buttons["cancel"].tap()
        XCTAssertTrue(app.buttons["keyboard"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testTypedTaskStaysOnHomeUntilNewTaskRestoresDispatch() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity"]
        app.launch()
        let mic = app.buttons["speak"]
        let decision = app.buttons["homeWork-restore"]
        XCTAssertTrue(decision.waitForExistence(timeout: 5))
        let fullWidth = mic.frame.width
        navigate("keyboard", in: app)
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        draft.tap()
        draft.typeText("Can you hear me?")
        app.buttons["send"].tap()
        XCTAssertTrue(app.staticTexts["result"].wait(for: \.label, toEqual: "I can hear you.", timeout: 5))
        XCTAssertTrue(app.buttons["home"].isSelected)
        XCTAssertFalse(draft.exists)
        XCTAssertFalse(decision.exists)
        XCTAssertFalse(app.buttons["keyboard"].exists)
        XCTAssertFalse(app.buttons["viewInActivity"].exists)
        XCTAssertLessThan(mic.frame.width, fullWidth)
        app.buttons["newTask"].tap()
        XCTAssertTrue(decision.waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["keyboard"].isHittable)
        XCTAssertTrue(mic.isEnabled)
        XCTAssertFalse(app.staticTexts["result"].exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testSpokenCommandMovesFromCaptureToItsOwnResultOnHome() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-reviewBeforeSending", "NO"]
        app.launch()
        let menu = app.buttons["previewMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        menu.tap()
        app.buttons["Command"].tap()
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.label.hasPrefix("Command"))
        mic.tap()
        let request = app.staticTexts["request"]
        XCTAssertTrue(request.waitForExistence(timeout: 3))
        XCTAssertTrue(request.label.hasPrefix("I looked over"))
        XCTAssertTrue(app.buttons["home"].isSelected)
        XCTAssertFalse(app.buttons["homeWork-restore"].exists)
        XCTAssertFalse(app.buttons["send"].exists)
        XCTAssertFalse(app.buttons["insertDictation"].exists)
        let result = app.staticTexts["result"]
        XCTAssertTrue(result.waitForExistence(timeout: 4))
        XCTAssertTrue(mic.isEnabled)
        XCTAssertFalse(app.buttons["cancel"].exists)
        XCTAssertFalse(app.buttons["keyboard"].exists)
        app.buttons["dismissResult"].tap()
        XCTAssertTrue(app.buttons["keyboard"].waitForExistence(timeout: 3))
        XCTAssertFalse(result.exists)
    }

    func testClosingRunningTaskAllowsADraftWithoutStoppingOrResending() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired"]
        app.launch()
        let menu = app.buttons["previewMenu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        menu.tap()
        app.buttons["Running"].tap()
        let request = app.staticTexts["request"]
        XCTAssertTrue(request.waitForExistence(timeout: 3))
        let title = request.label
        app.buttons["dismissResult"].tap()
        let resume = app.buttons["returnToTask"]
        XCTAssertTrue(resume.waitForExistence(timeout: 3))
        XCTAssertFalse(request.exists)
        navigate("keyboard", in: app)
        let draft = app.descendants(matching: .any)["draft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        draft.tap()
        draft.typeText("Wait for the other task")
        XCTAssertTrue(app.staticTexts["waitingToSend"].exists)
        XCTAssertFalse(app.buttons["send"].isEnabled)
        app.buttons["cancel"].tap()
        XCTAssertTrue(resume.waitForExistence(timeout: 3))
        resume.tap()
        XCTAssertTrue(request.wait(for: \.label, toEqual: title, timeout: 3))
        XCTAssertFalse(app.buttons["speak"].isEnabled)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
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
        if let hinge {
            hinge.angle = 0
            waitForLayout(app, unfolded: false)
        }
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.isHittable)
        XCTAssertEqual(mic.label, "Tap to start a task")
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
            waitForLayout(app, unfolded: true)
            XCTAssertTrue(mic.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertTrue(mic.label.hasPrefix("Dictating"))
            capture("Unfolded dictation")
        }
        mic.swipeRight()
        XCTAssertTrue(mic.label.hasPrefix("Command"))
        XCTAssertTrue((mic.value as? String ?? "").isEmpty)
        capture("Command")
        if let hinge {
            hinge.angle = 0
            waitForLayout(app, unfolded: false)
            XCTAssertTrue(mic.wait(for: \.isHittable, toEqual: true, timeout: 5))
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
            XCTAssertTrue(request.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertEqual(request.label, original)
            hinge.angle = 0
            XCTAssertTrue(request.wait(for: \.isHittable, toEqual: true, timeout: 5))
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
        app.buttons["settingsCategory"].tap()
        app.buttons["Voice"].tap()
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
            app.buttons["settingsCategory"].tap()
            app.buttons["Voice"].tap()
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
        if app.staticTexts["connection"].label != "Connected" || hint.label.contains("Settings → Devices") {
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
