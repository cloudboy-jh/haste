import XCTest

#if DEBUG && targetEnvironment(simulator)
@MainActor
final class ActivityTests: XCTestCase {
    private func launch() -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-reviewBeforeSending", "NO", "-activityAlerts", "YES"]
        app.launch()
        XCTAssertTrue(app.buttons["homeWork-restore"].waitForExistence(timeout: 5))
        return app
    }

    private func navigate(_ app: XCUIApplication, to page: String) {
        let destination = app.buttons[page]
        if !destination.exists { app.buttons["navigation"].tap() }
        XCTAssertTrue(destination.waitForExistence(timeout: 3))
        destination.tap()
    }

    private func openDecision(_ app: XCUIApplication) {
        navigate(app, to: "activity")
        let restore = app.buttons["work-restore"]
        XCTAssertTrue(restore.waitForExistence(timeout: 3))
        restore.tap()
        XCTAssertTrue(app.buttons["sendAnswer"].waitForExistence(timeout: 3))
    }

    func testDisconnectedAndIdleActivityUseOnePaneUntilOpeningWork() {
        continueAfterFailure = false
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-preview-offline", "-preview-idle-only"]
        app.launch()
        XCTAssertTrue(app.buttons["speak"].waitForExistence(timeout: 5))
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(app.buttons["sidebarProfile"].waitForExistence(timeout: 5))
        }
        navigate(app, to: "activity")
        func checkOverview(_ name: String) {
            let list = app.scrollViews["activityList"]
            XCTAssertTrue(list.waitForExistence(timeout: 3))
            XCTAssertGreaterThan(list.frame.width, app.frame.width * 0.6)
            XCTAssertFalse(app.scrollViews["workDetail"].exists)
            XCTAssertFalse(app.staticTexts["No selection"].exists)
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let reconnect = app.buttons["reconnect"]
        XCTAssertTrue(reconnect.waitForExistence(timeout: 3))
        XCTAssertTrue(app.staticTexts["Connecting securely…"].exists)
        XCTAssertFalse(app.staticTexts["Mac unavailable"].exists)
        checkOverview("Offline")
        reconnect.tap()
        XCTAssertTrue(app.staticTexts["Nothing active"].waitForExistence(timeout: 3))
        XCTAssertFalse(reconnect.exists)
        checkOverview("Idle")
        app.launchArguments = ["-preview-activity"]
        app.launch()
        XCTAssertTrue(app.buttons["homeWork-restore"].waitForExistence(timeout: 5))
        navigate(app, to: "activity")
        XCTAssertTrue(app.buttons["work-restore"].waitForExistence(timeout: 3))
        checkOverview("Activity overview")
        app.buttons["work-restore"].tap()
        XCTAssertTrue(app.buttons["sendAnswer"].waitForExistence(timeout: 3))
        app.buttons["backToActivity"].tap()
        XCTAssertTrue(app.buttons["work-restore"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.scrollViews["workDetail"].exists)
    }

    func testMachinesHasControlsTerminalsAndIdleSessionsButNotHasteReceipts() {
        let app = launch()
        navigate(app, to: "machines")
        let list = app.scrollViews["machineList"]
        XCTAssertTrue(list.waitForExistence(timeout: 3))
        XCTAssertTrue(list.buttons["machine-remote"].exists)
        XCTAssertTrue(list.buttons["machine-apps"].exists)
        XCTAssertTrue(list.buttons["activeDisplays"].exists)
        XCTAssertTrue(list.buttons["activeTasks"].exists)
        XCTAssertTrue(list.buttons["work-reconnect"].label.contains("Terminal"))
        let idle = list.buttons["work-idle"]
        if !idle.isHittable { list.swipeUp() }
        XCTAssertTrue(idle.waitForExistence(timeout: 3))
        XCTAssertTrue(idle.label.contains("Idle"))
        XCTAssertFalse(list.buttons["work-task"].exists)
        idle.tap()
        XCTAssertTrue(app.buttons["followUp"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.staticTexts["Search index"].exists)
        app.buttons["backToActivity"].tap()
        XCTAssertTrue(list.waitForExistence(timeout: 3))
        navigate(app, to: "activity")
        let activity = app.scrollViews["activityList"]
        XCTAssertTrue(activity.waitForExistence(timeout: 3))
        activity.swipeUp()
        XCTAssertTrue(activity.buttons["work-task"].waitForExistence(timeout: 3))
        XCTAssertFalse(activity.buttons["work-idle"].exists)
    }

    func testAnswerSelectionSurvivesFoldAndRequiresExplicitSend() {
        let app = launch()
        openDecision(app)
        let send = app.buttons["sendAnswer"]
        XCTAssertFalse(send.isEnabled)
        let choice = app.buttons["choice-0"]
        choice.tap()
        XCTAssertTrue(choice.isSelected)
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(app.scrollViews["activityList"].waitForExistence(timeout: 5))
            XCTAssertTrue(choice.isSelected)
            hinge.angle = 0
            XCTAssertTrue(app.scrollViews["activityList"].waitForNonExistence(timeout: 5))
            XCTAssertTrue(choice.isSelected)
        }
        XCTAssertTrue(send.isEnabled)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        send.tap()
        XCTAssertTrue(app.staticTexts["workReceipt"].wait(for: \.label, toEqual: "Preview · Reply accepted.", timeout: 4))
        XCTAssertFalse(send.exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testRevisedDecisionDropsChoiceAndRequiresReview() {
        let app = launch()
        openDecision(app)
        app.buttons["choice-0"].tap()
        XCTAssertTrue(app.buttons["sendAnswer"].isEnabled)
        app.buttons["previewMenu"].tap()
        app.buttons["Session changed"].tap()
        let review = app.buttons["reviewChange"]
        XCTAssertTrue(review.waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["choice-0"].exists)
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
        review.tap()
        XCTAssertTrue(review.waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.staticTexts["Checking the new layout"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
    }

    func testReadOnlyUpdateRemovesQuestionAndChoiceBeforeSending() {
        let app = launch()
        openDecision(app)
        let answer = app.buttons["choice-1"]
        XCTAssertTrue(answer.waitForExistence(timeout: 3))
        answer.tap()
        app.buttons["previewMenu"].tap()
        app.buttons["View only"].tap()
        XCTAssertTrue(answer.waitForNonExistence(timeout: 3))
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
        XCTAssertFalse(app.staticTexts["Restore each pane’s previous working folder too?"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
    }

    func testForegroundAlertIdentifiesAndOpensTheChangedItem() {
        let app = launch()
        app.buttons["previewMenu"].tap()
        app.buttons["Work finished"].tap()
        let alert = app.buttons["workAlert"]
        XCTAssertTrue(alert.waitForExistence(timeout: 3))
        for detail in ["Voice shortcuts", "OMP", "MacBook Pro", "Finished", "Open"] {
            XCTAssertTrue(alert.label.contains(detail), alert.label)
        }
        alert.tap()
        XCTAssertTrue(app.staticTexts["Voice shortcuts"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
    }

    func testFollowUpIsReviewOnlyAcrossFoldAndStaleRevisionNeverReroutes() throws {
        let app = launch()
        let menu = app.buttons["previewMenu"]
        menu.tap()
        app.buttons["Voice follow-up"].tap()
        let mic = app.buttons["speak"]
        XCTAssertTrue(mic.label.contains("Follow-up"))
        XCTAssertTrue(mic.label.contains("review"))
        mic.tap()
        let draft = app.descendants(matching: .any)["workDraft"].firstMatch
        XCTAssertTrue(draft.waitForExistence(timeout: 3))
        let words = try XCTUnwrap(draft.value as? String)
        XCTAssertTrue(words.hasPrefix("Check it with three"))
        let send = app.buttons["sendFollowUp"]
        XCTAssertTrue(send.isEnabled)
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(app.scrollViews["activityList"].waitForExistence(timeout: 5))
            XCTAssertEqual(draft.value as? String, words)
            capture("Unfolded follow-up")
            hinge.angle = 0
            XCTAssertTrue(app.scrollViews["activityList"].waitForNonExistence(timeout: 5))
            XCTAssertEqual(draft.value as? String, words)
        }
        capture("Follow-up")
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        menu.tap()
        app.buttons["Session changed"].tap()
        XCTAssertTrue(app.staticTexts["lostTarget"].waitForExistence(timeout: 3))
        XCTAssertEqual(draft.value as? String, words)
        XCTAssertFalse(send.isEnabled)
        XCTAssertFalse(mic.isEnabled)
        XCTAssertFalse(app.buttons["send"].exists)
        XCTAssertFalse(app.buttons["insertDictation"].exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }
}
#endif
