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

  func swipeFromLeftEdge(across fraction: CGFloat) {
    let width = app.windows.firstMatch.frame.width
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).withOffset(CGVector(dx: 8, dy: 0))
    from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: width * fraction, dy: 0)), withVelocity: .slow, thenHoldForDuration: 0.2)
  }

  func swipeBack(from screen: XCUIElement, _ name: String) {
    swipeFromLeftEdge(across: 0.25)
    let stayed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: screen)
    XCTAssertEqual(XCTWaiter().wait(for: [stayed], timeout: 2), .timedOut, "a swipe a quarter of the way across left \(name)")
    shot("\(name)-swipe-short")
    swipeFromLeftEdge(across: 0.7)
    let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: screen)
    XCTAssertEqual(XCTWaiter().wait(for: [gone], timeout: 10), .completed, "an edge swipe did not leave \(name)")
    shot("\(name)-swipe-back")
  }

  func zoomFirstVisual(on screen: XCUIElement, _ name: String) {
    let visual = element("label BEGINSWITH 'Open the' AND label ENDSWITH 'full screen'")
    guard visual.waitForExistence(timeout: 10) else { return }
    visual.tap()
    let zoom = element("identifier == 'zoom'")
    XCTAssertTrue(zoom.waitForExistence(timeout: 10), "the \(name)'s visual did not open full screen")
    shot("\(name)-zoom")
    swipeBack(from: zoom, "\(name)-zoom")
    XCTAssertTrue(screen.exists, "the swipe left the \(name) with its zoom")
  }

  func test5Ask() throws {
    app.launch()
    expectLiveQueue("asks-queue")
    let entry = element("identifier == 'ask-entry'")
    guard entry.waitForExistence(timeout: 30) else { throw XCTSkip("the paired profile has no open ask") }
    entry.tap()
    let screen = element("identifier == 'ask-screen'")
    XCTAssertTrue(screen.waitForExistence(timeout: 30), "the ask did not open")
    shot("ask")
    zoomFirstVisual(on: screen, "ask")
    swipeBack(from: screen, "ask")
    XCTAssertTrue(element("identifier == 'ask-entry'").waitForExistence(timeout: 10), "the swipe did not return to the queue")
  }

  func test6Garden() {
    app.launch()
    tab("Garden")
    let entry = element("identifier == 'seed-entry'")
    XCTAssertTrue(entry.waitForExistence(timeout: 60), "the garden shows no seed")
    shot("garden")
    entry.tap()
    let screen = element("identifier == 'seed-screen'")
    XCTAssertTrue(screen.waitForExistence(timeout: 30), "the seed did not open")
    shot("seed")
    zoomFirstVisual(on: screen, "seed")
    swipeBack(from: screen, "seed")
    XCTAssertTrue(element("identifier == 'seed-entry'").waitForExistence(timeout: 10), "the swipe did not return to the Garden")
  }

  func shotAfterPaint(_ name: String) {
    _ = XCTWaiter.wait(for: [XCTestExpectation(description: "the terminal paints, which no element reports")], timeout: 5)
    shot(name)
  }

  func sessionEntry(_ title: String) -> XCUIElement? {
    let waits = element("label BEGINSWITH[c] 'Waiting ·' OR label BEGINSWITH[c] 'Ended today ·'")
    let waitsTop = waits.exists ? waits.frame.minY : .infinity
    let rows = app.buttons.matching(identifier: "queue-entry").containing(NSPredicate(format: "label CONTAINS %@", title))
    return rows.allElementsBoundByIndex.first { $0.frame.minY < waitsTop }
  }

  func openSession(_ queueShot: String) throws -> XCUIElement {
    let title = try XCTUnwrap(env["ATTN_PROOF_SESSION"], "no session to open")
    app.launch()
    expectLiveQueue(queueShot)
    let entry = try XCTUnwrap(sessionEntry(title), "the queue has no session \(title)")
    let visible = app.windows.firstMatch.frame.insetBy(dx: 0, dy: 120)
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
    let to = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
    for _ in 0..<20 where !visible.contains(entry.frame) {
      from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.3)
    }
    entry.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
    let terminal = element("identifier == 'terminal'")
    if !terminal.waitForExistence(timeout: 30) { print(app.debugDescription) }
    XCTAssertTrue(terminal.exists, "the session showed no terminal")
    return terminal
  }

  func test7Terminal() throws {
    let terminal = try openSession("terminal-queue")
    shotAfterPaint("terminal")
    swipeBack(from: terminal, "terminal")
    expectLiveQueue("terminal-swipe-queue")
  }

  func test8Type() throws {
    let marker = try XCTUnwrap(env["ATTN_PROOF_MARKER"], "no marker to type")
    let terminal = try openSession("type-queue")
    let composer = app.textViews.matching(NSPredicate(format: "label BEGINSWITH 'Reply to the agent'")).firstMatch
    if !composer.waitForExistence(timeout: 30) { print(app.debugDescription) }
    XCTAssertTrue(composer.exists, "the session has no composer")
    composer.tap()
    composer.typeText("attn iOS proof \(marker): typed on the phone, no reply needed")
    button("Send").tap()
    let delivered = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in !((composer.value as? String) ?? "").contains(marker) }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [delivered], timeout: 300), .completed, "the home never delivered the marker")
    if button("Hide").exists { button("Hide").tap() }
    shotAfterPaint("type-delivered")
    terminal.swipeDown()
    terminal.swipeDown()
    shotAfterPaint("type-scrolled")
    terminal.doubleTap()
    shotAfterPaint("type-bottom")
  }

  func test9Forget() {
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
