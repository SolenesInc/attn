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

  func test13ApprovalLaunch() {
    app.launch()
    allowNotifications()
    XCUIDevice.shared.press(.home)
    XCTAssertTrue(app.wait(for: .runningBackground, timeout: 30), "attn did not go to the background")
  }

  func approvalActions(_ subject: String, _ name: String) -> XCUIApplication {
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    if let dir = env["ATTN_PROOF_DIR"] {
      try? Data().write(to: URL(fileURLWithPath: dir).appendingPathComponent(".push-\(name)"))
    }
    let banner = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", subject)).firstMatch
    XCTAssertTrue(banner.waitForExistence(timeout: 30), "no notification for \(subject)")
    XCTAssertFalse(springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Always allows'")).firstMatch.exists, "the notification for \(subject) still names the patterns Always allows")
    banner.press(forDuration: 1.5)
    XCTAssertTrue(springboard.buttons["Refuse"].waitForExistence(timeout: 10), "the notification for \(subject) offers no Refuse")
    shot("\(name)-actions")
    return springboard
  }

  func test14ApprovalActions() {
    let springboard = approvalActions("git push origin main", "approval")
    XCTAssertTrue(springboard.buttons["Now"].exists, "the notification offers no Now")
    XCTAssertTrue(springboard.buttons["Always"].exists, "the notification offers no Always")
    springboard.buttons["Refuse"].tap()
    let field = springboard.descendants(matching: .any).matching(NSPredicate(format: "placeholderValue == 'Why (optional)…'")).firstMatch
    XCTAssertFalse(field.waitForExistence(timeout: 3), "Refuse opened a text field")
    let answered = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Not sent'")).firstMatch
    XCTAssertTrue(answered.waitForExistence(timeout: 30), "Refuse did not reach attn, which answers an unpaired home with Not sent")
    shot("approval-refuse-sent")
  }

  func test15ApprovalOnce() {
    let springboard = approvalActions("rm -rf build", "approval-once")
    XCTAssertTrue(springboard.buttons["Now"].exists, "the notification offers no Now")
    XCTAssertFalse(springboard.buttons["Always"].exists, "a call with no lasting choice offers Always")
    XCUIDevice.shared.press(.home)
  }

  func test16ApprovalRefuseOnly() {
    let springboard = approvalActions("needs approval: git status", "approval-partial")
    XCTAssertFalse(springboard.buttons["Now"].exists, "a command longer than it shows offers Now")
    XCTAssertFalse(springboard.buttons["Always"].exists, "a command longer than it shows offers Always")
    XCUIDevice.shared.press(.home)
  }

  func test17ChatReply() {
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    XCUIDevice.shared.perform(NSSelectorFromString("pressLockButton"))
    if let dir = env["ATTN_PROOF_DIR"] {
      try? Data().write(to: URL(fileURLWithPath: dir).appendingPathComponent(".push-chat-reply"))
    }
    let note = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'take an umbrella'")).firstMatch
    XCTAssertTrue(note.waitForExistence(timeout: 30), "no notification for the chat's reply")
    XCUIDevice.shared.press(.home)
    shot("chat-reply-lock")
    note.swipeLeft()
    let view = springboard.buttons["View"]
    if !view.waitForExistence(timeout: 5) { note.swipeLeft() }
    XCTAssertTrue(view.waitForExistence(timeout: 10), "a swipe shows no View")
    view.tap()
    let send = springboard.buttons["Send"]
    XCTAssertTrue(send.waitForExistence(timeout: 10), "the chat's notification opened no reply field")
    shot("chat-reply-field")
    springboard.typeText("Pack the umbrella in the car")
    shot("chat-reply-typed")
    send.tap()
    let answered = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Not sent'")).firstMatch
    XCTAssertTrue(answered.waitForExistence(timeout: 30), "the reply did not reach attn, which answers an unpaired home with Not sent")
    shot("chat-reply-sent")
  }

  func swipeFromLeftEdge(across fraction: CGFloat) {
    let width = app.windows.firstMatch.frame.width
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).withOffset(CGVector(dx: 8, dy: 0))
    from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: width * fraction, dy: 0)), withVelocity: .slow, thenHoldForDuration: 0.2)
  }

  func shootDuringHold(_ name: String) {
    if let dir = env["ATTN_PROOF_DIR"] {
      try? Data().write(to: URL(fileURLWithPath: dir).appendingPathComponent(".hold-\(name)"))
    }
  }

  func holdHalfwayThenLetGo(_ name: String) {
    shootDuringHold(name)
    let width = app.windows.firstMatch.frame.width
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).withOffset(CGVector(dx: 8, dy: 0))
    from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: width * 0.55, dy: 0)), withVelocity: .slow, thenHoldForDuration: 3)
  }

  func swipeBack(from screen: XCUIElement, _ name: String) {
    swipeFromLeftEdge(across: 0.25)
    let stayed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: screen)
    XCTAssertEqual(XCTWaiter().wait(for: [stayed], timeout: 2), .timedOut, "a swipe a quarter of the way across left \(name)")
    shot("\(name)-swipe-short")
    holdHalfwayThenLetGo("\(name)-swipe-hold")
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

  func typeAboveKeyboard(into field: XCUIElement, _ name: String) {
    XCTAssertTrue(field.waitForExistence(timeout: 10), "no \(name) field")
    field.tap()
    let keyboard = app.keyboards.firstMatch
    XCTAssertTrue(keyboard.waitForExistence(timeout: 10), "no keyboard for \(name)")
    let clear = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in field.frame.maxY <= keyboard.frame.minY }, object: nil)
    let cleared = XCTWaiter().wait(for: [clear], timeout: 5) == .completed
    if !cleared { shot("\(name)-hidden") }
    XCTAssertTrue(cleared, "\(name) stays under the keyboard")
    let lines = [
      "Typed on the phone with the keyboard open.", "A second line.", "A third line.", "A fourth line.",
      "A fifth line.",
    ]
    field.typeText(lines[0])
    for line in lines.dropFirst() {
      let shownHeight = field.frame.height
      field.typeText("\n" + line)
      let more = XCTNSPredicateExpectation(
        predicate: NSPredicate { _, _ in field.frame.height > shownHeight }, object: nil)
      let lineShows = XCTWaiter().wait(for: [more], timeout: 5) == .completed
      if !lineShows { shot("\(name)-under-keyboard") }
      XCTAssertTrue(lineShows, "\"\(line)\" went under the keyboard in \(name)")
    }
    let typed = lines.joined(separator: "\n")
    let kept = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in field.value as? String == typed }, object: nil)
    let keptTyping = XCTWaiter().wait(for: [kept], timeout: 5) == .completed
    shot("\(name)-keyboard")
    XCTAssertTrue(keptTyping, "\(name) holds \(String(describing: field.value)), not what was typed")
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
    typeAboveKeyboard(into: app.textViews.matching(NSPredicate(format: "label BEGINSWITH 'Note'")).firstMatch, "ask-note")
    swipeBack(from: screen, "ask")
    XCTAssertTrue(element("identifier == 'ask-entry'").waitForExistence(timeout: 10), "the swipe did not return to the queue")
  }

  func test18Files() throws {
    let subject = try XCTUnwrap(env["ATTN_PROOF_FILES"], "no ask to open")
    app.launch()
    let entry = element("identifier == 'ask-entry' AND label CONTAINS '\(subject)'")
    XCTAssertTrue(entry.waitForExistence(timeout: 60), "the queue has no ask \(subject)")
    entry.tap()
    let screen = element("identifier == 'ask-screen'")
    XCTAssertTrue(screen.waitForExistence(timeout: 30), "the ask did not open")
    shot("files-ask")
    let labels = app.links.allElementsBoundByIndex.map(\.label)
    if labels.isEmpty { print(app.debugDescription) }
    XCTAssertFalse(labels.isEmpty, "the ask links nothing")
    for label in labels {
      let name = "files-" + label.replacingOccurrences(of: " ", with: "-")
      app.links.matching(NSPredicate(format: "label == %@", label)).firstMatch.tap()
      let from = Date()
      let system = app.buttons.matching(NSPredicate(format: "label ==[c] 'close' OR label ==[c] 'done' OR identifier CONTAINS 'Done'")).firstMatch
      let saved = element("identifier == 'file-saved'")
      while !saved.exists && !system.exists && Date().timeIntervalSince(from) < 300 {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
      }
      XCTAssertTrue(saved.exists || system.exists, "\(label) did not open")
      print("ATTN_PROOF_TIME \(label): \(Date().timeIntervalSince(from)) s")
      shotAfterPaint(name)
      if app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'plays no WebM'")).firstMatch.exists {
        button("Share…").tap()
        let sheet = app.otherElements["ActivityListView"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 10), "\(label) did not reach the share sheet")
        shotAfterPaint("\(name)-share")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.1)).tap()
        XCTAssertTrue(sheet.waitForNonExistence(timeout: 10), "the share sheet of \(label) did not close")
      } else if !button("‹ Back").exists {
        if !system.exists { app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap() }
        if !system.waitForExistence(timeout: 10) { print(app.debugDescription) }
        XCTAssertTrue(system.exists, "the viewer of \(label) offers no way back")
        shot("\(name)-controls")
        XCUIDevice.shared.orientation = .landscapeLeft
        shotAfterPaint("\(name)-turned")
        XCUIDevice.shared.orientation = .portrait
        if !system.waitForExistence(timeout: 2) { app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap() }
        XCTAssertTrue(system.waitForExistence(timeout: 10), "the viewer of \(label) lost its way back when it turned")
        system.tap()
        XCTAssertTrue(button("‹ Back").waitForExistence(timeout: 10), "the viewer of \(label) did not close")
        shot("\(name)-closed")
      }
      button("‹ Back").tap()
      XCTAssertTrue(screen.waitForExistence(timeout: 10), "\(label) did not go back to the ask")
    }
  }

  func shownSeeds() -> [String] {
    let window = app.windows.firstMatch.frame
    return app.buttons.matching(identifier: "seed-entry").allElementsBoundByIndex
      .filter { $0.exists && window.contains($0.frame) }
      .map(\.label)
  }

  func seedEntry(_ label: String) -> XCUIElement {
    app.buttons.matching(identifier: "seed-entry").matching(NSPredicate(format: "label == %@", label)).firstMatch
  }

  func test6Garden() {
    app.launch()
    tab("Garden")
    let entry = element("identifier == 'seed-entry'")
    XCTAssertTrue(entry.waitForExistence(timeout: 60), "the garden shows no seed")
    shot("garden")
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.8))
    let to = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2))
    for _ in 0..<8 {
      from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .fast, thenHoldForDuration: 0.3)
    }
    let far = shownSeeds()
    XCTAssertGreaterThan(far.count, 2, "the Garden shows too few rows far down")
    shot("garden-far")
    seedEntry(far[far.count / 2]).tap()
    let screen = element("identifier == 'seed-screen'")
    XCTAssertTrue(screen.waitForExistence(timeout: 30), "the seed did not open")
    shot("seed")
    zoomFirstVisual(on: screen, "seed")
    swipeBack(from: screen, "seed")
    XCTAssertTrue(entry.waitForExistence(timeout: 10), "the swipe did not return to the Garden")
    XCTAssertEqual(shownSeeds(), far, "the Garden is not at the rows it showed before the seed opened")
    shot("garden-back")
  }

  func test6Plot() throws {
    app.launch()
    tab("Garden")
    let entry = element("identifier == 'seed-entry'")
    XCTAssertTrue(entry.waitForExistence(timeout: 60), "the garden shows no seed")
    let plot = entry.label
    entry.tap()
    let plotBack = button("‹ Garden")
    XCTAssertTrue(plotBack.waitForExistence(timeout: 30), "the seed did not open")
    let child = element("identifier == 'seed-entry'")
    guard child.waitForExistence(timeout: 10) else { throw XCTSkip("the Garden's first seed \(plot) has no child") }
    let childTitle = child.label
    child.tap()
    let childBack = button("‹ \(plot)")
    XCTAssertTrue(childBack.waitForExistence(timeout: 30), "the child \(childTitle) did not open over \(plot)")
    shot("child")
    swipeBack(from: childBack, "child")
    XCTAssertTrue(plotBack.exists, "the swipe did not return to the plot")
    XCTAssertTrue(seedEntry(childTitle).exists, "the plot under its child lost its children")
  }

  func shotAfterPaint(_ name: String) {
    _ = XCTWaiter.wait(for: [XCTestExpectation(description: "the view paints, which no element reports")], timeout: 5)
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

  func test11Notifications() {
    app.launch()
    tab("Pairings")
    XCTAssertTrue(element("label == 'online'").waitForExistence(timeout: 60), "the pairing is not online")
    let notifications = button("Notifications")
    XCTAssertTrue(notifications.waitForExistence(timeout: 30), "the pairing row has no Notifications")
    notifications.tap()
    let roles = element("label == 'Chosen roles'")
    XCTAssertTrue(roles.waitForExistence(timeout: 30), "no Notifications screen")
    shot("notifications-all")
    roles.tap()
    XCTAssertTrue(element("label == 'Builder'").waitForExistence(timeout: 30), "Chosen roles shows no roles")
    shot("notifications-roles")
    element("label == 'Builder'").tap()
    let builderOff = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == '0' OR value == 0"), object: element("label == 'Builder'"))
    _ = XCTWaiter().wait(for: [builderOff], timeout: 30)
    shot("notifications-builder-off")
    element("label == 'All agents'").tap()
    XCTAssertTrue(element("label == 'Builder'").waitForNonExistence(timeout: 30), "All agents still lists roles")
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

  func test12Timing() throws {
    let link = try XCTUnwrap(URL(string: "attn://timing"))
    app.launch()
    allowNotifications()
    XCUIDevice.shared.system.open(link)
    XCTAssertTrue(button("Run").waitForExistence(timeout: 60), "attn://timing opened no timing screen in a running app")
    app.terminate()
    XCUIDevice.shared.system.open(link)
    let run = button("Run")
    XCTAssertTrue(run.waitForExistence(timeout: 60), "attn://timing opened no timing screen at launch")
    shot("timing")
    run.tap()
    let table = element("identifier == 'timing-table'")
    XCTAssertTrue(table.waitForExistence(timeout: 1800), "the timing run gave no table")
    shot("timing-table")
    if let dir = env["ATTN_PROOF_DIR"] {
      try table.label.write(to: URL(fileURLWithPath: dir).appendingPathComponent("timing.md"), atomically: true, encoding: .utf8)
    }
  }

  func test10Tile() {
    app.launch()
    allowNotifications()
    let tile = element("identifier == 'tile-proof-view'")
    XCTAssertTrue(tile.waitForExistence(timeout: 60), "no tile proof view: was the app built with ATTN_TILE_PROOF=1?")
    XCTAssertTrue(element("label == 'saved order none'").waitForExistence(timeout: 10), "the board saved an order before any touch")
    shot("tile")
    shootDuringHold("tile-drag-hold")
    let card = tile.coordinate(withNormalizedOffset: CGVector(dx: 0.135, dy: 0.22))
    card.press(forDuration: 0.2, thenDragTo: tile.coordinate(withNormalizedOffset: CGVector(dx: 0.38, dy: 0.22)), withVelocity: .slow, thenHoldForDuration: 3)
    let saved = element("label == 'saved order c-2 c-3 | c-1 c-4 c-5 | c-6 c-7 | c-8'")
    if !saved.waitForExistence(timeout: 10) { print(app.debugDescription) }
    XCTAssertTrue(saved.exists, "the drag did not reach the script: it saved no move")
    shot("tile-moved")

    let pulse = element("identifier == 'tile-proof-pulse'")
    let scroll = element("identifier == 'tile-proof-pulse-scroll'")
    let cover = element("identifier == 'tile-proof-cover'")
    expectPulsing(pulse, "the pulse tile draws no frames on screen")
    scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.95))
      .press(forDuration: 0.1, thenDragTo: scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: -1)), withVelocity: .slow, thenHoldForDuration: 0.3)
    shot("tile-scrolled-out")
    expectStill(pulse, "the pulse tile kept drawing while scrolled out of its scroll view")
    scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.05))
      .press(forDuration: 0.1, thenDragTo: scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 2)), withVelocity: .slow, thenHoldForDuration: 0.3)
    expectShown(pulse, 1, "the pulse tile did not hear it was shown again after scrolling back")
    expectPulsing(pulse, "the pulse tile draws no frames after scrolling back")
    shot("tile-scrolled-back")
    cover.tap()
    expectStill(pulse, "the pulse tile kept drawing while covered")
    cover.tap()
    expectShown(pulse, 2, "the pulse tile did not hear it was shown again after uncovering")
    expectPulsing(pulse, "the pulse tile draws no frames after uncovering")
  }

  func framesOf(_ pulse: XCUIElement) -> Int {
    Int(pulse.label.split(separator: ",")[0].split(separator: " ").last ?? "") ?? -1
  }

  func expectPulsing(_ pulse: XCUIElement, _ why: String) {
    let from = framesOf(pulse)
    let more = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in self.framesOf(pulse) > from }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [more], timeout: 10), .completed, "\(why): \(pulse.label)")
  }

  func expectStill(_ pulse: XCUIElement, _ why: String) {
    Thread.sleep(forTimeInterval: 1)
    let held = pulse.label
    Thread.sleep(forTimeInterval: 4)
    XCTAssertEqual(pulse.label, held, why)
  }

  func expectShown(_ pulse: XCUIElement, _ times: Int, _ why: String) {
    let shown = element("identifier == 'tile-proof-pulse' AND label CONTAINS ', shown \(times), away '")
    XCTAssertTrue(shown.waitForExistence(timeout: 10), "\(why): \(pulse.label)")
    XCTAssertFalse(pulse.label.hasSuffix("away 0.0"), "the pulse tile heard it was away for no time: \(pulse.label)")
  }
}
