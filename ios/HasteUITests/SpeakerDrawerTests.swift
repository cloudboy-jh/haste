import XCTest

#if DEBUG && targetEnvironment(simulator)
@MainActor
final class SpeakerDrawerTests: XCTestCase {
    func testAdjustmentsStayInDrawerAndPersistAcrossDismissal() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired"]
        app.launch()
        let shortcut = app.buttons["shortcut-speakers"]
        XCTAssertTrue(shortcut.waitForExistence(timeout: 5))
        // Never operate a real Mac if Preview didn't launch.
        XCTAssertTrue(app.buttons["previewMenu"].exists)
        shortcut.tap()
        let percent = app.staticTexts["volumePercent"]
        XCTAssertTrue(percent.waitForExistence(timeout: 3))
        let initial = try XCTUnwrap(Int(percent.label.dropLast()))
        app.buttons["Volume down"].tap()
        XCTAssertEqual(percent.label, "\(initial - 10)%")
        app.buttons["Volume up"].tap()
        XCTAssertEqual(percent.label, "\(initial)%")
        let mute = app.buttons["toggleMute"]
        mute.tap()
        XCTAssertEqual(mute.label, "Unmute Mac")
        mute.tap()
        XCTAssertEqual(mute.label, "Mute Mac")
        // XCTest drags to a fraction of the control bounds, not the thumb's
        // travel. Both ends have exact values regardless of the display width.
        let slider = app.sliders["macVolume"]
        slider.adjust(toNormalizedSliderPosition: 1)
        XCTAssertEqual(percent.label, "100%")
        XCTAssertFalse(app.buttons["Volume up"].isEnabled)
        slider.adjust(toNormalizedSliderPosition: 0)
        XCTAssertEqual(percent.label, "0%")
        XCTAssertFalse(app.buttons["Volume down"].isEnabled)
        slider.adjust(toNormalizedSliderPosition: 0.75)
        let changed = try XCTUnwrap(Int(percent.label.dropLast()))
        XCTAssertTrue((initial + 1 ..< 100).contains(changed))
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = "Mac volume"
        shot.lifetime = .keepAlways
        add(shot)
        XCTAssertFalse(app.buttons["dismissResult"].exists)
        // The Duo's app coordinates can describe the unrotated inner display.
        // Tap empty space above the hare relative to the actual control.
        app.buttons["speak"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0))
            .withOffset(CGVector(dx: 0, dy: -40)).tap()
        XCTAssertTrue(percent.waitForNonExistence(timeout: 3))
        shortcut.tap()
        XCTAssertTrue(percent.wait(for: \.label, toEqual: "\(changed)%", timeout: 3))
        app.buttons["closeVolume"].tap()
        XCTAssertTrue(percent.waitForNonExistence(timeout: 3))
    }
}
#endif
