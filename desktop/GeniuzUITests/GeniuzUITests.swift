//
//  GeniuzUITests.swift
//  GeniuzUITests
//
//  Created by Jack C Crawford 2 on 3/30/26.
//

import XCTest

final class GeniuzUITests: XCTestCase {

    override func setUpWithError() throws {
        // Put setup code here. This method is called before the invocation of each test method in the class.

        // In UI tests it is usually best to stop immediately when a failure occurs.
        continueAfterFailure = false

        // In UI tests it’s important to set the initial state - such as interface orientation - required for your tests before they run. The setUp method is a good place to do this.
    }

    override func tearDownWithError() throws {
        // Put teardown code here. This method is called after the invocation of each test method in the class.
    }

    @MainActor
    func testExample() throws {
        // UI tests must launch the application that they test.
        let app = XCUIApplication()
        // The app starts nothing of its own when tests launched it: it must not run as
        // Geniuz on the data directory of whoever runs the tests (AppDelegate.startedByTests).
        app.launchEnvironment["GENIUZ_STARTED_BY_TESTS"] = "1"
        app.launch()

        // Use XCTAssert and related functions to verify your tests produce the correct results.
        // XCUIAutomation Documentation
        // https://developer.apple.com/documentation/xcuiautomation
    }

    @MainActor
    func testLaunchPerformance() throws {
        // This measures how long it takes to launch your application.
        measure(metrics: [XCTApplicationLaunchMetric()]) {
            let app = XCUIApplication()
            app.launchEnvironment["GENIUZ_STARTED_BY_TESTS"] = "1"
            app.launch()
        }
    }
}
