//
//  GeniuzUITestsLaunchTests.swift
//  GeniuzUITests
//
//  Created by Jack C Crawford 2 on 3/30/26.
//

import XCTest

final class GeniuzUITestsLaunchTests: XCTestCase {

    override class var runsForEachTargetApplicationUIConfiguration: Bool {
        true
    }

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    @MainActor
    func testLaunch() throws {
        let app = XCUIApplication()
        // As in GeniuzUITests: a copy that tests launch starts nothing of its own.
        app.launchEnvironment["GENIUZ_STARTED_BY_TESTS"] = "1"
        app.launch()

        // Insert steps here to perform after app launch but before taking a screenshot,
        // such as logging into a test account or navigating somewhere in the app
        // XCUIAutomation Documentation
        // https://developer.apple.com/documentation/xcuiautomation

        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = "Launch Screen"
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
