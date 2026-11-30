import XCTest

final class PhoneProof: XCTestCase {
  let env = ProcessInfo.processInfo.environment
  let app = XCUIApplication()

  override func setUp() {
    continueAfterFailure = false
  }

  func shot(_ name: String) {
    guard let dir = env["ATTN_PROOF_DIR"] else { return }
    let png = XCUIScreen.main.screenshot().pngRepresentation
    try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
  }

  func element(_ format: String) -> XCUIElement {
    app.descendants(matching: .any).matching(NSPredicate(format: format)).firstMatch
  }

  func button(_ label: String) -> XCUIElement {
    app.buttons.matching(NSPredicate(format: "label == %@", label)).firstMatch
  }

  func tab(_ label: String) {
    let tab = element("label == '\(label)'")
    XCTAssertTrue(tab.waitForExistence(timeout: 60), "no \(label) tab")
    tab.tap()
  }

  func allowNotifications() {
    let allow = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Allow"]
    if allow.waitForExistence(timeout: 10) { allow.tap() }
  }

  func expectLiveQueue(_ name: String) {
    let crew = element("label BEGINSWITH[c] 'Crew ·'")
    if !crew.waitForExistence(timeout: 90) { print(app.debugDescription) }
    XCTAssertTrue(crew.exists, "the queue shows no Crew section")
    XCTAssertTrue(element("label BEGINSWITH[c] 'Working ·'").waitForExistence(timeout: 30), "the queue shows no Working section")
    shot(name)
  }

  func test1Pair() throws {
    let code = try XCTUnwrap(env["ATTN_PAIR_CODE"], "no pairing code")
    app.launch()
    allowNotifications()
    tab("Pairings")
    XCTAssertFalse(element("identifier == 'pairing-row'").waitForExistence(timeout: 5), "this Simulator is already paired: run the forget step first")
    let field = app.textViews.matching(NSPredicate(format: "label BEGINSWITH 'Pairing code'")).firstMatch
    XCTAssertTrue(field.waitForExistence(timeout: 20), "no pairing code field")
    UIPasteboard.general.string = code
    field.tap()
    field.press(forDuration: 1.2)
    let paste = app.menuItems["Paste"]
    XCTAssertTrue(paste.waitForExistence(timeout: 10), "no Paste in the field's menu")
    paste.tap()
    shot("pair-code-pasted")
    button("Pair").tap()
    expectLiveQueue("pair-queue")
  }

  func test2Relaunch() {
    app.terminate()
    app.launch()
    allowNotifications()
    expectLiveQueue("relaunch-queue")
    tab("Pairings")
    XCTAssertTrue(element("identifier == 'pairing-row'").waitForExistence(timeout: 30), "no pairing")
    XCTAssertTrue(element("label == 'online'").waitForExistence(timeout: 60), "the pairing is not online")
    shot("relaunch-pairings")
  }

  func test3Background() {
    app.launch()
    tab("Pairings")
    XCTAssertTrue(element("identifier == 'pairing-row'").waitForExistence(timeout: 30), "no pairing")
    XCUIDevice.shared.press(.home)
    XCTAssertTrue(app.wait(for: .runningBackground, timeout: 30), "attn did not go to the background")
  }

  func test4TapNotification() {
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.005))
      .press(forDuration: 0.1, thenDragTo: springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.7)))
    let note = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'iOS push proof'")).firstMatch
    XCTAssertTrue(note.waitForExistence(timeout: 30), "no notification")
    shot("push-notification")
    note.tap()
    XCTAssertTrue(app.wait(for: .runningForeground, timeout: 30), "the tap did not open attn")
    expectLiveQueue("push-tap-queue")
  }

  func test5Ask() throws {
    app.launch()
    expectLiveQueue("asks-queue")
    let entry = element("identifier == 'ask-entry'")
    guard entry.waitForExistence(timeout: 30) else { throw XCTSkip("the paired profile has no open ask") }
    entry.tap()
    XCTAssertTrue(element("identifier == 'ask-screen'").waitForExistence(timeout: 30), "the ask did not open")
    shot("ask")
  }

  func test6Garden() {
    app.launch()
    tab("Garden")
    let entry = element("identifier == 'seed-entry'")
    XCTAssertTrue(entry.waitForExistence(timeout: 60), "the garden shows no seed")
    shot("garden")
    entry.tap()
    XCTAssertTrue(element("identifier == 'seed-screen'").waitForExistence(timeout: 30), "the seed did not open")
    shot("seed")
  }

  func test7Terminal() throws {
    let title = try XCTUnwrap(env["ATTN_PROOF_SESSION"], "no session to open")
    app.launch()
    expectLiveQueue("terminal-queue")
    let entry = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", title)).firstMatch
    XCTAssertTrue(entry.waitForExistence(timeout: 30), "the queue has no session \(title)")
    for _ in 0..<20 where !entry.isHittable { app.swipeUp() }
    entry.tap()
    XCTAssertTrue(element("identifier == 'terminal'").waitForExistence(timeout: 30), "the session showed no terminal")
    _ = XCTWaiter.wait(for: [XCTestExpectation(description: "the terminal paints, which no element reports")], timeout: 10)
    shot("terminal")
  }

  func test8Forget() {
    app.launch()
    tab("Pairings")
    XCTAssertTrue(element("identifier == 'pairing-row'").waitForExistence(timeout: 30), "no pairing")
    XCTAssertTrue(element("label == 'online'").waitForExistence(timeout: 60), "the pairing is not online")
    let rows = app.descendants(matching: .any).matching(identifier: "pairing-row")
    while rows.count > 0 {
      let before = rows.count
      button("Forget").tap()
      let fewer = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in rows.count < before }, object: nil)
      XCTAssertEqual(XCTWaiter().wait(for: [fewer], timeout: 60), .completed, "Forget left the pairing")
    }
    shot("forget-done")
  }
}
