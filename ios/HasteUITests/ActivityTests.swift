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
        XCTAssertTrue(destination.waitForExistence(timeout: 3))
        destination.tap()
        if page == "machines" {
            let full = app.buttons["openMachines"]
            XCTAssertTrue(full.waitForExistence(timeout: 3))
            full.tap()
        }
    }

    private func openDecision(_ app: XCUIApplication) {
        navigate(app, to: "activity")
        let restore = app.buttons["work-restore"]
        XCTAssertTrue(restore.waitForExistence(timeout: 3))
        restore.tap()
        XCTAssertTrue(app.buttons["sendAnswer"].waitForExistence(timeout: 3))
    }

    func testWalkthroughKeepsTheTaskOpenAndDropsOldChoicesWhenRewinding() {
        let app = launch()
        func choose(_ label: String) {
            app.buttons["previewMenu"].tap()
            app.buttons[label].tap()
        }
        func capture(_ stage: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = stage
            shot.lifetime = .keepAlways
            add(shot)
        }
        choose("Start walkthrough")
        let detail = app.scrollViews["workDetail"]
        XCTAssertTrue(detail.staticTexts["Planning the layout"].waitForExistence(timeout: 3))
        capture("Plan")
        for (stage, message) in [("Build", "Building pane and folder restore"),
                                 ("Test", "Running regression tests"),
                                 ("Blocked", "Two regression tests failed"),
                                 ("Review", "Restore each pane’s previous working folder too?"),
                                 ("Finished", "Split panes restored")] {
            choose("Next: \(stage)")
            XCTAssertTrue(detail.staticTexts[message].waitForExistence(timeout: 3))
            XCTAssertFalse(app.buttons["reviewChange"].exists)
            XCTAssertFalse(app.buttons["workAlert"].exists)
            if stage == "Review" {
                app.buttons["choice-0"].tap()
                XCTAssertTrue(app.buttons["sendAnswer"].isEnabled)
            }
            capture(stage)
            if stage == "Test" {
                let workers = detail.descendants(matching: .any)["workers"].firstMatch
                let regression = detail.descendants(matching: .any)
                    .matching(NSPredicate(format: "label BEGINSWITH 'Regression tests'")).firstMatch
                XCTAssertTrue(regression.exists)
                workers.tap()
                XCTAssertTrue(regression.waitForNonExistence(timeout: 3))
                workers.tap()
                XCTAssertTrue(regression.waitForExistence(timeout: 3))
            }
        }
        XCTAssertTrue(app.buttons["followUp"].exists)
        choose("Task steps")
        app.buttons["Review"].tap()
        XCTAssertTrue(app.buttons["sendAnswer"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["sendAnswer"].isEnabled)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        choose("preview-Activity")
        XCTAssertTrue(app.buttons["homeWork-restore"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
    }

    func testDisconnectedAndIdleActivityUseOnePaneAndActiveDuoShowsSplitView() {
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
            XCTAssertTrue(app.buttons["activity"].wait(for: \.isHittable, toEqual: true, timeout: 5))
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
        if hinge != nil {
            XCTAssertTrue(app.staticTexts["Select a task"].exists)
            XCTAssertLessThan(app.scrollViews["activityList"].frame.width, app.frame.width * 0.6)
        } else {
            checkOverview("Activity overview")
        }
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
        XCTAssertTrue(list.sliders["macVolume"].exists)
        XCTAssertTrue(list.buttons["machine-apps"].exists)
        XCTAssertTrue(list.buttons["activeDisplays"].exists)
        XCTAssertTrue(list.buttons["activeTasks"].exists)
        XCTAssertTrue(app.staticTexts["machineCounts"].label.contains("2 working"))
        XCTAssertFalse(app.buttons["machine-Files"].exists)
        XCTAssertEqual(app.buttons["speak"].label, "Talk to MacBook Pro")
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        app.buttons["machine-Apps"].tap()
        let compi = app.buttons["app-102"]
        XCTAssertTrue(compi.waitForExistence(timeout: 3))
        compi.tap()
        XCTAssertTrue(app.staticTexts["Window 2 · Display 1"].waitForExistence(timeout: 3))
        capture("Running apps")
        app.buttons["machine-System"].tap()
        XCTAssertTrue(list.buttons["activeDisplays"].waitForExistence(timeout: 3))
        capture("System")
        list.buttons["activeDisplays"].tap()
        XCTAssertTrue(app.buttons["refreshSnapshot"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.descendants(matching: .any)["displayMap"].firstMatch.waitForExistence(timeout: 3))
        app.buttons["machine-Terminals"].tap()
        let terminal = list.buttons["work-reconnect"]
        XCTAssertTrue(terminal.waitForExistence(timeout: 3))
        XCTAssertTrue(terminal.label.contains("Terminal"))
        XCTAssertTrue(terminal.label.contains("GPT-6.3 Astra"))
        let session = list.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Session 1, Compi'")).firstMatch
        XCTAssertTrue(session.waitForExistence(timeout: 3))
        session.tap()
        let pane = list.buttons["work-compi:Sample_Mac-12345:1-2"]
        XCTAssertTrue(pane.waitForExistence(timeout: 3))
        XCTAssertTrue(list.staticTexts["Tab 2"].exists)
        capture("Terminals")
        let hinge = XCUIDevice.shared.hinge
        let original = hinge?.angle
        defer { if let original { hinge?.angle = original } }
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(list.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertTrue(pane.isHittable)
            capture("Unfolded terminals")
        }
        pane.tap()
        XCTAssertTrue(app.staticTexts["Attached terminal in Compi."].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["followUp"].exists)
        XCTAssertFalse(app.buttons["stopWork"].exists)
        app.buttons["backToActivity"].tap()
        XCTAssertTrue(pane.wait(for: \.isHittable, toEqual: true, timeout: 3))
        XCTAssertTrue(app.buttons["machine-Terminals"].isSelected)
        app.buttons["machine-Agents"].tap()
        XCTAssertTrue(list.buttons["work-voice"].waitForExistence(timeout: 3))
        XCTAssertTrue(list.buttons["work-voice"].label.contains("3 workers"))
        capture("Agents")
        if let hinge {
            hinge.angle = 0
            XCTAssertTrue(app.buttons["machine-Agents"].wait(for: \.isSelected, toEqual: true, timeout: 5))
            capture("Closed agents")
        }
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

    func testOfflineMachinesDropsControlsUntilReconnect() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-preview-offline"]
        app.launch()
        navigate(app, to: "machines")
        XCTAssertTrue(app.staticTexts["MacBook Pro is offline"].waitForExistence(timeout: 3))
        XCTAssertEqual(app.buttons["speak"].label, "MacBook Pro · Offline")
        XCTAssertFalse(app.buttons["speak"].isEnabled)
        XCTAssertFalse(app.buttons["keyboard"].isEnabled)
        XCTAssertFalse(app.buttons["machine-Apps"].exists)
        XCTAssertFalse(app.buttons["work-restore"].exists)
        XCTAssertFalse(app.sliders["macVolume"].exists)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Machine offline"
        shot.lifetime = .keepAlways
        add(shot)
        app.buttons["reconnect"].tap()
        XCTAssertTrue(app.buttons["machine-Agents"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["speak"].isEnabled)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testMachineRevisionChangeCannotRedirectFollowUp() {
        let app = launch()
        navigate(app, to: "machines")
        app.buttons["machine-Agents"].tap()
        app.buttons["work-layout"].tap()
        XCTAssertTrue(app.buttons["followUp"].waitForExistence(timeout: 3))
        app.buttons["previewMenu"].tap()
        app.buttons["Session changed"].tap()
        XCTAssertTrue(app.buttons["reviewChange"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["followUp"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testRemotePlaybackAndAppShortcutsReturnToTheRightResult() {
        let app = launch()
        let machines = app.buttons["machines"]
        machines.tap()
        app.buttons["run-Pause Spotify"].tap()
        XCTAssertTrue(app.buttons["run-Resume Spotify"].waitForExistence(timeout: 4))
        let track = app.staticTexts["trackTitle"]
        let original = track.label
        XCTAssertTrue(app.staticTexts["Playback paused"].exists)
        XCTAssertTrue(app.staticTexts["request"].waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["run-Resume Spotify"].isHittable)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Playback result"
        shot.lifetime = .keepAlways
        add(shot)
        app.buttons["collapseResult"].tap()
        app.buttons["run-Next track in Spotify"].tap()
        XCTAssertTrue(app.buttons["run-Pause Spotify"].waitForExistence(timeout: 4))
        XCTAssertNotEqual(track.label, original)
        machines.tap()
        app.buttons["run-Previous track in Spotify"].tap()
        XCTAssertTrue(track.wait(for: \.label, toEqual: original, timeout: 4))
        machines.tap()
        app.buttons["machine-app-102"].tap()
        let result = app.staticTexts["result"]
        XCTAssertTrue(result.wait(for: \.label, toEqual: "Preview · Showing Compi.", timeout: 4))
        machines.tap()
        app.buttons["shortcut-brave"].tap()
        XCTAssertTrue(result.wait(for: \.label, toEqual: "Preview · Opened a new Brave tab.", timeout: 4))
    }

    func testCommandDockStaysOutsideTheListAndTargetsTheSameMacAcrossFolds() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-fleet", "-dockPlacement", "Automatic"]
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        app.launch()
        let mic = app.buttons["speak"]
        let keyboard = app.buttons["keyboard"]
        let more = app.buttons["navigation"]
        func check(_ list: String, _ title: String, unfolded: Bool) {
            let content = app.scrollViews[list]
            XCTAssertTrue(content.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertTrue(mic.isHittable)
            XCTAssertTrue(keyboard.isHittable)
            XCTAssertEqual(mic.label, "Talk to MacBook Pro")
            XCTAssertLessThanOrEqual(content.frame.maxY, mic.frame.minY)
            XCTAssertLessThanOrEqual(keyboard.frame.maxX, mic.frame.minX)
            if unfolded {
                XCTAssertEqual(more.frame.midY, mic.frame.midY, accuracy: 2)
                XCTAssertLessThan(more.frame.maxX, keyboard.frame.minX)
            } else if hinge != nil {
                XCTAssertLessThan(mic.frame.maxX, more.frame.minX)
            } else {
                XCTAssertLessThan(mic.frame.maxY, more.frame.minY)
            }
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = title
            shot.lifetime = .keepAlways
            add(shot)
        }
        hinge?.angle = .pi
        navigate(app, to: "activity")
        check("activityList", "Activity dock", unfolded: hinge != nil)
        app.buttons["work-review"].tap()
        check("workDetail", "Studio task", unfolded: hinge != nil)
        if let hinge {
            hinge.angle = 0
            XCTAssertTrue(app.scrollViews["activityList"].waitForNonExistence(timeout: 5))
            check("workDetail", "Closed task", unfolded: false)
        }
        app.buttons["machines"].swipeUp()
        check("machineList", "Machines dock", unfolded: false)
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(app.buttons["work-voice"].wait(for: \.isHittable, toEqual: true, timeout: 5))
            check("machineList", "Open Machines dock", unfolded: true)
        }
        keyboard.tap()
        XCTAssertTrue(app.descendants(matching: .any)["draft"].firstMatch.waitForExistence(timeout: 3))
        XCTAssertEqual(app.buttons["computer"].label, "MacBook Pro")
        XCTAssertFalse(app.buttons["navigation"].exists)
    }

    func testDockRemoteDismissesWithoutLosingTheTaskOrSubmittingAnAnswer() {
        let hinge = XCUIDevice.shared.hinge
        let initial = hinge?.angle
        defer { if let initial { hinge?.angle = initial } }
        let app = launch()
        let machines = app.buttons["machines"]
        let full = app.buttons["openMachines"]
        let list = app.scrollViews["activityList"]
        let review = app.scrollViews["workDetail"]
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        hinge?.angle = 0
        XCTAssertTrue(machines.wait(for: \.isHittable, toEqual: true, timeout: 5))
        machines.tap()
        XCTAssertTrue(full.waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["keyboard"].isHittable)
        capture("Compact remote")
        full.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0)).withOffset(CGVector(dx: 0, dy: -42)).tap()
        XCTAssertTrue(full.waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["speak"].isHittable)
        machines.swipeUp()
        XCTAssertTrue(app.scrollViews["machineList"].waitForExistence(timeout: 4))
        XCTAssertFalse(full.exists)
        XCTAssertTrue(app.sliders["macVolume"].isHittable)
        capture("Machines")
        if let hinge {
            hinge.angle = .pi
            let sessions = app.buttons["work-voice"]
            XCTAssertTrue(sessions.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertGreaterThan(sessions.frame.minX, app.sliders["macVolume"].frame.maxX)
            capture("Unfolded Machines")
            hinge.angle = 0
        }
        openDecision(app)
        let choice = app.buttons["choice-0"]
        choice.tap()
        XCTAssertTrue(choice.isSelected)
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(list.waitForExistence(timeout: 5))
            capture("Activity review")
            machines.tap()
            XCTAssertTrue(full.waitForExistence(timeout: 3))
            capture("Unfolded remote")
            machines.tap()
            XCTAssertTrue(choice.wait(for: \.isSelected, toEqual: true, timeout: 3))
            list.swipeUp()
            let last = list.buttons["work-task"]
            XCTAssertTrue(last.wait(for: \.isHittable, toEqual: true, timeout: 3))
            hinge.angle = 0
            XCTAssertTrue(list.waitForNonExistence(timeout: 5))
            XCTAssertTrue(review.isHittable)
            hinge.angle = .pi
            XCTAssertTrue(last.wait(for: \.isHittable, toEqual: true, timeout: 5))
        }
        XCTAssertTrue(choice.isSelected)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
    }

    func testPhonePlanCanBeAnsweredAndStoppedWhileItsCommandIsPending() {
        let app = launch()
        app.buttons["previewMenu"].tap()
        app.buttons["Approval"].tap()
        let approve = app.buttons["approveWork"]
        XCTAssertTrue(approve.waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["home"].isSelected)
        XCTAssertTrue(app.staticTexts["Restore the layout when Compi reopens?"].exists)
        XCTAssertTrue(app.staticTexts["Test reopening with two and three panes."].exists)
        XCTAssertEqual(approve.label, "Accept")
        XCTAssertEqual(app.buttons["declineWork"].label, "Decline")
        XCTAssertFalse(app.buttons["sendAnswer"].exists)
        XCTAssertFalse(app.buttons["dismissWork"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        let hinge = XCUIDevice.shared.hinge
        let original = hinge?.angle
        defer { if let original { hinge?.angle = original } }
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(approve.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertFalse(app.scrollViews["activityList"].exists)
            hinge.angle = 0
        }
        if !approve.isHittable { app.swipeUp() }
        XCTAssertTrue(approve.wait(for: \.isHittable, toEqual: true, timeout: 5))
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Plan ready"
        shot.lifetime = .keepAlways
        add(shot)
        approve.tap()
        let stop = app.buttons["stopWork"]
        XCTAssertTrue(stop.waitForExistence(timeout: 3))
        XCTAssertFalse(approve.exists)
        stop.tap()
        app.alerts.buttons["Stop task"].tap()
        XCTAssertTrue(app.staticTexts["result"].wait(for: \.label, toEqual: "Turn cancelled", timeout: 4))
        XCTAssertFalse(stop.exists)
        XCTAssertTrue(app.buttons["viewInActivity"].waitForExistence(timeout: 3))
        app.buttons["viewInActivity"].tap()
        let detail = app.scrollViews["workDetail"]
        XCTAssertTrue(detail.staticTexts["Turn cancelled"].waitForExistence(timeout: 3))
        XCTAssertTrue(detail.staticTexts["Restore split panes"].exists)
    }

    func testClosingAPlanDoesNotAnswerAndActivityDeclineTargetsThatPlan() {
        let app = launch()
        app.buttons["previewMenu"].tap()
        app.buttons["Approval"].tap()
        XCTAssertTrue(app.buttons["approveWork"].waitForExistence(timeout: 3))
        app.buttons["dismissResult"].tap()
        XCTAssertTrue(app.buttons["returnToTask"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["approveWork"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        app.buttons["returnToTask"].tap()
        let activity = app.buttons["viewInActivity"]
        XCTAssertTrue(activity.waitForExistence(timeout: 3))
        if !activity.isHittable { app.swipeUp() }
        activity.tap()
        XCTAssertTrue(app.scrollViews["workDetail"].waitForExistence(timeout: 3))
        let decline = app.buttons["declineWork"]
        XCTAssertEqual(decline.label, "Decline")
        if !decline.isHittable { app.scrollViews["workDetail"].swipeUp() }
        decline.tap()
        XCTAssertTrue(app.staticTexts["Request declined"].waitForExistence(timeout: 4))
        XCTAssertFalse(app.buttons["stopWork"].exists)
    }

    func testSafetyApprovalIsNotAPlanAndReadOnlyExplainsHowToRespond() {
        let app = launch()
        navigate(app, to: "activity")
        app.buttons["work-tabs"].tap()
        let approve = app.buttons["approveWork"]
        XCTAssertTrue(approve.waitForExistence(timeout: 3))
        XCTAssertEqual(approve.label, "Approve")
        XCTAssertEqual(app.buttons["declineWork"].label, "Deny")
        app.buttons["previewMenu"].tap()
        app.buttons["View only"].tap()
        XCTAssertTrue(approve.waitForNonExistence(timeout: 3))
        XCTAssertFalse(app.buttons["declineWork"].exists)
        let help = app.descendants(matching: .any)["workUnavailable"].firstMatch
        XCTAssertTrue(help.waitForExistence(timeout: 3))
        XCTAssertTrue(help.label.contains("Direct work"))
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
    }

    func testRunningStepStaysVisibleAfterTestsAndBranchIsInDetails() {
        let app = launch()
        navigate(app, to: "activity")
        let row = app.buttons["work-voice"]
        XCTAssertTrue(row.waitForExistence(timeout: 3))
        XCTAssertTrue(row.label.contains("Running regression tests"), row.label)
        XCTAssertFalse(row.label.contains("fix/voice-shortcuts"))
        row.tap()
        let detail = app.scrollViews["workDetail"]
        XCTAssertTrue(detail.staticTexts["Branch: fix/voice-shortcuts"].waitForExistence(timeout: 3))
        XCTAssertTrue(detail.staticTexts["Haste"].exists)
        XCTAssertFalse(app.buttons["followUp"].exists)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Session progress"
        shot.lifetime = .keepAlways
        add(shot)
    }

    func testFileActivityExpandsAndStaysOpenAcrossFolds() {
        let hinge = XCUIDevice.shared.hinge
        let original = hinge?.angle
        defer { if let original { hinge?.angle = original } }
        hinge?.angle = 0
        let app = launch()
        navigate(app, to: "activity")
        let list = app.scrollViews["activityList"]
        let row = list.buttons["work-voice"]
        XCTAssertTrue(row.wait(for: \.isHittable, toEqual: true, timeout: 5))
        XCTAssertFalse(row.label.contains("Speech.swift"))
        row.tap()

        let detail = app.scrollViews["workDetail"]
        let files = detail.descendants(matching: .any)["workFiles"].firstMatch
        func file(_ name: String) -> XCUIElement {
            detail.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", name)).firstMatch
        }
        func capture(_ name: String) {
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.name = name
            shot.lifetime = .keepAlways
            add(shot)
        }
        let edited = file("Speech.swift")
        let read = file("Cargo.toml")
        XCTAssertTrue(files.wait(for: \.isHittable, toEqual: true, timeout: 5))
        XCTAssertTrue(files.label.contains("2 edited"))
        XCTAssertTrue(files.label.contains("2 read"))
        XCTAssertFalse(edited.exists)
        capture("File summary")
        files.tap()
        XCTAssertTrue(edited.waitForExistence(timeout: 3))
        XCTAssertTrue(edited.label.contains("Edited"))
        XCTAssertTrue(edited.label.contains("24 additions"))
        XCTAssertTrue(edited.label.contains("8 deletions"))
        XCTAssertTrue(read.label.contains("Read"))
        XCTAssertFalse(read.label.contains("additions"))
        XCTAssertLessThan(edited.frame.minY, read.frame.minY)
        XCTAssertTrue(detail.staticTexts["Branch: fix/voice-shortcuts"].exists)
        capture("File activity")
        if let hinge {
            hinge.angle = .pi
            XCTAssertTrue(list.waitForExistence(timeout: 5))
            XCTAssertTrue(edited.wait(for: \.isHittable, toEqual: true, timeout: 5))
            XCTAssertLessThanOrEqual(list.frame.maxX, detail.frame.minX)
            capture("File activity unfolded")
            hinge.angle = 0
            XCTAssertTrue(list.waitForNonExistence(timeout: 5))
            XCTAssertTrue(edited.wait(for: \.isHittable, toEqual: true, timeout: 5))
            capture("File activity folded")
        }
        files.tap()
        XCTAssertTrue(edited.waitForNonExistence(timeout: 3))
        XCTAssertFalse(read.exists)
    }

    func testActivityReportAndPlaybackReceiptUseTheirOwnControls() {
        let app = launch()
        navigate(app, to: "activity")
        let list = app.scrollViews["activityList"]
        func open(_ id: String) {
            XCTAssertTrue(list.waitForExistence(timeout: 3))
            let row = list.buttons["work-\(id)"]
            if !row.isHittable { list.swipeUp() }
            XCTAssertTrue(row.wait(for: \.isHittable, toEqual: true, timeout: 3))
            row.tap()
        }
        open("layout")
        let changes = app.scrollViews["workDetail"].descendants(matching: .any)["changes"].firstMatch
        XCTAssertTrue(changes.waitForExistence(timeout: 3))
        XCTAssertEqual(changes.label, "2 files, 26 additions, 12 deletions")
        XCTAssertTrue(app.buttons["followUp"].exists)
        app.buttons["backToActivity"].tap()
        open("music")
        XCTAssertTrue(app.buttons["Pause"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["followUp"].exists)
        XCTAssertFalse(changes.exists)
        app.buttons["Pause"].tap()
        XCTAssertTrue(app.staticTexts["Playback paused"].waitForExistence(timeout: 4))
    }

    func testDismissHidesADecisionWithoutAnsweringAndClearOnlyAffectsFilteredResults() {
        let app = launch()
        openDecision(app)
        app.buttons["dismissWork"].tap()
        let list = app.scrollViews["activityList"]
        XCTAssertTrue(list.waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["work-restore"].waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["work-tabs"].exists)
        app.buttons["searchWork"].tap()
        let search = app.textFields["activitySearch"]
        XCTAssertTrue(search.waitForExistence(timeout: 3))
        search.tap()
        search.typeText("sign-in")
        XCTAssertTrue(app.buttons["work-layout"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["work-music"].exists)
        app.buttons["clearResults"].tap()
        let confirm = app.alerts.buttons["Clear results"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 3))
        app.alerts.buttons["Cancel"].tap()
        XCTAssertTrue(confirm.waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["work-layout"].exists)
        app.buttons["clearResults"].tap()
        XCTAssertTrue(confirm.waitForExistence(timeout: 3))
        confirm.tap()
        XCTAssertTrue(app.buttons["work-layout"].waitForNonExistence(timeout: 3))
        app.buttons["Close search"].tap()
        XCTAssertTrue(app.buttons["work-music"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["work-tabs"].exists)
        XCTAssertTrue(app.buttons["work-voice"].exists)
        XCTAssertFalse(app.buttons["work-layout"].exists)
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

    private func openStopDialog(_ app: XCUIApplication) {
        navigate(app, to: "activity")
        let row = app.buttons["work-reconnect"]
        XCTAssertTrue(row.waitForExistence(timeout: 3))
        if !row.isHittable { app.scrollViews["activityList"].swipeUp() }
        row.tap()
        let stop = app.buttons["stopWork"]
        XCTAssertTrue(stop.waitForExistence(timeout: 3))
        stop.tap()
        XCTAssertTrue(app.buttons["Stop turn"].waitForExistence(timeout: 3))
    }

    func testOnlyExplicitStopRequestsCancellationOfTheSelectedTurn() {
        let app = launch()
        openStopDialog(app)
        app.buttons["Stop turn"].tap()
        XCTAssertTrue(app.staticTexts["workReceipt"].wait(for: \.label, toEqual: "Preview · Stop request accepted.", timeout: 4))
        XCTAssertTrue(app.staticTexts["Turn cancelled"].exists)
        XCTAssertFalse(app.buttons["stopWork"].exists)
        XCTAssertFalse(app.staticTexts["request"].exists)
    }

    func testStopRequiresConfirmationAndCannotStopATurnThatChanged() {
        let app = launch()
        openStopDialog(app)
        app.buttons["Cancel"].tap()
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
        app.buttons["previewMenu"].tap()
        app.buttons["Session changed"].tap()
        XCTAssertTrue(app.buttons["reviewChange"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["stopWork"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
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

    func testMacDecisionReplacesPhoneControlsWithoutAnotherAnswer() {
        let app = launch()
        navigate(app, to: "activity")
        app.buttons["work-tabs"].tap()
        XCTAssertTrue(app.buttons["approveWork"].waitForExistence(timeout: 3))
        app.buttons["previewMenu"].tap()
        app.buttons["Session changed"].tap()
        XCTAssertTrue(app.scrollViews["workDetail"].staticTexts["Checking the new layout"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["approveWork"].exists)
        XCTAssertFalse(app.buttons["declineWork"].exists)
        XCTAssertFalse(app.buttons["reviewChange"].exists)
        XCTAssertFalse(app.staticTexts["workReceipt"].exists)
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

    func testFailureAlertShowsFailedTestsWithoutOfferingASuccessFollowUp() {
        let app = launch()
        app.buttons["previewMenu"].tap()
        app.buttons["Work blocked"].tap()
        let alert = app.buttons["workAlert"]
        XCTAssertTrue(alert.waitForExistence(timeout: 3))
        XCTAssertTrue(alert.label.contains("Failed"))
        alert.tap()
        XCTAssertTrue(app.staticTexts["Two regression tests failed"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.buttons["followUp"].exists)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Blocked"
        shot.lifetime = .keepAlways
        add(shot)
    }

    func testForegroundAlertIdentifiesAndOpensTheChangedItem() {
        let app = launch()
        app.buttons["previewMenu"].tap()
        app.buttons["Work finished"].tap()
        let alert = app.buttons["workAlert"]
        XCTAssertTrue(alert.waitForExistence(timeout: 3))
        for detail in ["Voice shortcuts", "Claude Code", "Opus 4.6", "MacBook Pro", "Finished", "Open"] {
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
