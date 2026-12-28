import XCTest

#if DEBUG && targetEnvironment(simulator)
@MainActor
final class SettingsTests: XCTestCase {
    private func settings(offline: Bool) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-preview-activity", "-preview-settings"]
        if offline { app.launchArguments.append("-preview-offline") }
        app.launch()
        let category = app.buttons["settingsCategory"]
        XCTAssertTrue(category.waitForExistence(timeout: 5))
        category.tap()
        return app
    }

    func testPhoneShowsPlanAccessWithoutOfferingToGrantIt() {
        let app = settings(offline: false)
        app.buttons["Devices"].tap()
        let plans = app.descendants(matching: .any)["reviewPlansAccess"].firstMatch
        XCTAssertTrue(plans.waitForExistence(timeout: 3))
        XCTAssertEqual(plans.value as? String, "On")
        XCTAssertNotEqual(plans.elementType, .switch)
        XCTAssertFalse(app.switches["Review plans"].exists)
    }

    func testPrivacyDoesNotPresentLastKnownAccessAsCurrentWhenOffline() {
        let app = settings(offline: true)
        app.buttons["Privacy & permissions"].tap()
        let devices = app.buttons["viewDevices"]
        XCTAssertTrue(devices.waitForExistence(timeout: 3))
        devices.tap()
        XCTAssertTrue(app.buttons["privateRouteSettings"].waitForExistence(timeout: 3))
        XCTAssertFalse(app.descendants(matching: .any)["reviewPlansAccess"].firstMatch.exists)
        XCTAssertFalse(app.descendants(matching: .any)["remoteAccess"].firstMatch.exists)
    }
}
#endif
