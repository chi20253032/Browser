import XCTest

/// Touches the lab while it is being filmed.
final class Touch: XCTestCase {
    @MainActor func testPress() {
        let app = start("press")
        for id in ["circle", "bar", "circle", "bar"] {
            app.buttons[id].press(forDuration: 1.0)
            Thread.sleep(forTimeInterval: 1.2)
        }
    }
    @MainActor func testMenu() {
        let app = start("menu")
        for _ in 0..<3 {
            app.buttons["menu"].tap()
            Thread.sleep(forTimeInterval: 1.6)
            app.coordinate(withNormalizedOffset: .init(dx: 0.2, dy: 0.9)).tap()
            Thread.sleep(forTimeInterval: 1.4)
        }
    }
    @MainActor private func start(_ motion: String) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-motion", motion]
        app.launch()
        Thread.sleep(forTimeInterval: 1)
        return app
    }
}
