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
    expectLiveQueue("relaunch-queue")
    tab("Pairings")
    XCTAssertTrue(element("identifier == 'pairing-row'").waitForExistence(timeout: 30), "no pairing")
    XCTAssertTrue(element("label == 'online'").waitForExistence(timeout: 60), "the pairing is not online")
    shot("relaunch-pairings")
  }

  func test3Forget() {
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
