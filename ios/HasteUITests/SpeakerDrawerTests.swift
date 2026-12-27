import XCTest

#if DEBUG && targetEnvironment(simulator)
@MainActor
final class SpeakerDrawerTests: XCTestCase {
    func testAdjustmentsStayInDrawerAndPersistAcrossDismissal() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-paired"]
        app.launch()
        let machines = app.buttons["machines"]
        XCTAssertTrue(app.buttons["previewMenu"].waitForExistence(timeout: 5))
        machines.tap()
        let shortcut = app.buttons["shortcut-speakers"]
        XCTAssertTrue(shortcut.waitForExistence(timeout: 3))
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
        // Drag past each stop. XCTest's normalized adjustment can finish
        // a point short of the end of the track on narrower controls.
        let slider = app.sliders["macVolume"]
        func drag(from start: CGFloat, to end: CGFloat) {
            slider.coordinate(withNormalizedOffset: CGVector(dx: start, dy: 0.5))
                .press(forDuration: 0.1, thenDragTo: slider.coordinate(withNormalizedOffset: CGVector(dx: end, dy: 0.5)))
        }
        drag(from: CGFloat(initial) / 100, to: 1.05)
        XCTAssertEqual(percent.label, "100%")
        XCTAssertFalse(app.buttons["Volume up"].isEnabled)
        drag(from: 0.92, to: -0.05)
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
        machines.tap()
        XCTAssertTrue(percent.waitForNonExistence(timeout: 3))
        machines.tap()
        XCTAssertTrue(shortcut.waitForExistence(timeout: 3))
        shortcut.tap()
        XCTAssertTrue(percent.wait(for: \.label, toEqual: "\(changed)%", timeout: 3))
        app.buttons["closeVolume"].tap()
        XCTAssertTrue(percent.waitForNonExistence(timeout: 3))
    }
}
#endif
