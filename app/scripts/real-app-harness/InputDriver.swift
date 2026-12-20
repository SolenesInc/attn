import AppKit
import ApplicationServices
import Foundation

enum DriverError: Error, CustomStringConvertible {
    case usage(String)
    case appNotRunning(String)
    case accessibilityDenied
    case displayUnavailable(String)
    case invalidArgument(String)
    case eventCreationFailed(String)

    var description: String {
        switch self {
        case let .usage(message):
            return message
        case let .appNotRunning(bundleId):
            return "App is not running for bundle id \(bundleId)"
        case .accessibilityDenied:
            return "Accessibility permission is required for the real app harness input driver."
        case let .displayUnavailable(reason):
            return "Input cannot be delivered: \(reason). Wake the display (and unlock the screen) before running packaged-app scenarios."
        case let .invalidArgument(message):
            return message
        case let .eventCreationFailed(message):
            return message
        }
    }
}

struct Options {
    var bundleId = "com.attn.manager"
    var promptAccessibility = false
    var command: String?
    var text: String?
    var key: String?
    var keyCode: Int?
    var relativeX: Double?
    var relativeY: Double?
    var toRelativeX: Double?
    var toRelativeY: Double?
    var modifiers = [String]()
    var menuPath = [String]()
    var visiblePx: Int?
    var windowTitle: String?
    var steps: Int = 1
    var centre: CGPoint?
    var activates = true
}

func parseOptions() throws -> Options {
    var options = Options()
    var index = 1
    let args = CommandLine.arguments

    while index < args.count {
        let arg = args[index]
        switch arg {
        case "activate", "activate_background", "quit_wait", "frontmost", "display_state", "windowid", "windowlist", "windowstack", "text", "key", "keycode", "move", "click", "right_click", "middle_click", "drag", "menu", "menu_keys", "window_park", "screens", "global_key", "global_text", "global_capture", "pointer_top_edge", "wait_window_centre", "drag_between", "permissions", "wait_frontmost", "hide", "hidden":
            options.command = arg
        case "--centre":
            index += 1
            let parts = index < args.count ? args[index].split(separator: ",").compactMap { Double($0) } : []
            guard parts.count == 2 else {
                throw DriverError.invalidArgument("Missing or invalid value for --centre; give x,y in top-left global points")
            }
            options.centre = CGPoint(x: parts[0], y: parts[1])
        case "--window-title":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --window-title")
            }
            options.windowTitle = args[index]
        case "--steps":
            index += 1
            guard index < args.count, let value = Int(args[index]), value > 0 else {
                throw DriverError.invalidArgument("Missing or invalid value for --steps")
            }
            options.steps = value
        case "--visible-px":
            index += 1
            guard index < args.count, let value = Int(args[index]), value > 0 else {
                throw DriverError.invalidArgument("Missing or invalid value for --visible-px")
            }
            options.visiblePx = value
        case "--bundle-id":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --bundle-id")
            }
            options.bundleId = args[index]
        case "--prompt-accessibility":
            options.promptAccessibility = true
        case "--no-activate":
            options.activates = false
        case "--text":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --text")
            }
            options.text = args[index]
        case "--key":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --key")
            }
            options.key = args[index]
        case "--key-code":
            index += 1
            guard index < args.count, let code = Int(args[index]) else {
                throw DriverError.invalidArgument("Missing or invalid value for --key-code")
            }
            options.keyCode = code
        case "--modifiers":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --modifiers")
            }
            options.modifiers = args[index]
                .split(separator: ",")
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                .filter { !$0.isEmpty }
        case "--relative-x":
            index += 1
            guard index < args.count, let value = Double(args[index]) else {
                throw DriverError.invalidArgument("Missing or invalid value for --relative-x")
            }
            options.relativeX = value
        case "--relative-y":
            index += 1
            guard index < args.count, let value = Double(args[index]) else {
                throw DriverError.invalidArgument("Missing or invalid value for --relative-y")
            }
            options.relativeY = value
        case "--to-relative-x":
            index += 1
            guard index < args.count, let value = Double(args[index]) else {
                throw DriverError.invalidArgument("Missing or invalid value for --to-relative-x")
            }
            options.toRelativeX = value
        case "--to-relative-y":
            index += 1
            guard index < args.count, let value = Double(args[index]) else {
                throw DriverError.invalidArgument("Missing or invalid value for --to-relative-y")
            }
            options.toRelativeY = value
        case "--path":
            index += 1
            guard index < args.count else {
                throw DriverError.invalidArgument("Missing value for --path")
            }
            options.menuPath = args[index]
                .split(separator: ">")
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
        case "--help", "-h":
            throw DriverError.usage("""
            Usage:
              InputDriver.swift activate [--bundle-id com.attn.manager]
              InputDriver.swift activate_background [--bundle-id ...]
              InputDriver.swift frontmost
              InputDriver.swift hidden [--bundle-id ...]
              InputDriver.swift display_state
              InputDriver.swift windowid [--bundle-id ...] [--window-title <substring>]
              InputDriver.swift windowlist [--bundle-id ...]
              InputDriver.swift text --text "hello" [--bundle-id ...] [--prompt-accessibility]
              InputDriver.swift key --key d [--modifiers command,option]
              InputDriver.swift keycode --key-code 36 [--modifiers command]
              InputDriver.swift move --relative-x 0.75 --relative-y 0.5 [--window-title <substring>]
              InputDriver.swift click --relative-x 0.75 --relative-y 0.5 [--modifiers command] [--window-title <substring>]
              InputDriver.swift middle_click --relative-x 0.75 --relative-y 0.5 [--modifiers shift] [--window-title <substring>]
              InputDriver.swift menu --path "File>New Session" [--bundle-id ...]
              InputDriver.swift menu_keys [--bundle-id ...]
              InputDriver.swift window_park --visible-px 200 [--bundle-id ...] [--window-title <substring>]
              InputDriver.swift screens

            --window-title matches windows owned by --bundle-id whose title CONTAINS the given
            substring (case-insensitive), such as a secondary panel; without it, the largest
            layer-0 onscreen window is used.

            --no-activate makes text, key, keycode, move and the clicks post their input
            without first bringing --bundle-id to the front, so a click on a nonactivating
            panel leaves the app in front where it was.
            """)
        default:
            throw DriverError.invalidArgument("Unknown argument: \(arg)")
        }
        index += 1
    }

    guard options.command != nil else {
        throw DriverError.usage("Missing command. Use activate, activate_background, frontmost, display_state, windowid, windowlist, text, key, keycode, move, click, or menu.")
    }

    return options
}

func findRunningApp(bundleId: String) -> NSRunningApplication? {
    NSRunningApplication.runningApplications(withBundleIdentifier: bundleId).first
}

func runningPID(bundleId: String) throws -> pid_t {
    guard let app = findRunningApp(bundleId: bundleId) else {
        throw DriverError.appNotRunning(bundleId)
    }
    return app.processIdentifier
}

func activateApp(bundleId: String) throws {
    guard let app = findRunningApp(bundleId: bundleId) else {
        throw DriverError.appNotRunning(bundleId)
    }
    app.unhide()
    let activated = app.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
    Thread.sleep(forTimeInterval: 0.2)
    if !activated && frontmostBundleIdentifier() != bundleId {
        throw DriverError.eventCreationFailed("Failed to activate \(bundleId); frontmost=\(frontmostBundleIdentifier())")
    }
}

// Non-activating resolution: verify the app is running but do not change
// frontmost. Returns the process-scoped AX handle so callers can drive menus
// or window-chrome actions without an HID event tap.
func axApplication(bundleId: String) throws -> (pid: pid_t, element: AXUIElement) {
    let pid = try runningPID(bundleId: bundleId)
    return (pid, AXUIElementCreateApplication(pid))
}

func axCopyAttribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var raw: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(element, name as CFString, &raw)
    return status == .success ? raw : nil
}

func axChildren(_ element: AXUIElement) -> [AXUIElement] {
    guard let raw = axCopyAttribute(element, kAXChildrenAttribute as String) else {
        return []
    }
    return (raw as? [AXUIElement]) ?? []
}

func axTitle(_ element: AXUIElement) -> String? {
    axCopyAttribute(element, kAXTitleAttribute as String) as? String
}

func axRole(_ element: AXUIElement) -> String? {
    axCopyAttribute(element, kAXRoleAttribute as String) as? String
}

// Descend one level: find a child (direct or inside the owning AXMenu) whose
// title matches `segment`. AppKit menus expose a two-tier shape where menu
// items are wrapped in an AXMenu intermediate; flatten that for traversal.
func axFindNext(_ element: AXUIElement, title segment: String) -> AXUIElement? {
    for child in axChildren(element) {
        if axTitle(child) == segment {
            return child
        }
    }
    for child in axChildren(element) where axRole(child) == "AXMenu" {
        if let match = axFindNext(child, title: segment) {
            return match
        }
    }
    return nil
}

func axPressMenuItem(bundleId: String, path: [String]) throws {
    guard !path.isEmpty else {
        throw DriverError.invalidArgument("menu --path requires at least one segment")
    }
    let (_, appElement) = try axApplication(bundleId: bundleId)
    guard let rawMenuBar = axCopyAttribute(appElement, kAXMenuBarAttribute as String) else {
        throw DriverError.eventCreationFailed("App \(bundleId) exposes no AX menu bar")
    }
    var current = rawMenuBar as! AXUIElement
    for segment in path {
        guard let next = axFindNext(current, title: segment) else {
            throw DriverError.eventCreationFailed(
                "AX menu path segment \(segment.debugDescription) not found under \(path.joined(separator: ">"))"
            )
        }
        current = next
    }
    let pressStatus = AXUIElementPerformAction(current, kAXPressAction as CFString)
    guard pressStatus == .success else {
        throw DriverError.eventCreationFailed(
            "AXPressAction on menu item \(path.joined(separator: ">")) failed (status=\(pressStatus.rawValue))"
        )
    }
}

func axKeyEquivalents(_ element: AXUIElement) -> [[String: Any]] {
    var found: [[String: Any]] = []
    for child in axChildren(element) {
        let key = axCopyAttribute(child, kAXMenuItemCmdCharAttribute as String) as? String
        if let key, !key.isEmpty {
            let modifiers = axCopyAttribute(child, kAXMenuItemCmdModifiersAttribute as String) as? Int
            found.append(["title": axTitle(child) ?? "", "key": key, "modifiers": modifiers ?? 0])
        }
        found.append(contentsOf: axKeyEquivalents(child))
    }
    return found
}

func axMenuKeys(bundleId: String) throws -> [[String: Any]] {
    let (_, appElement) = try axApplication(bundleId: bundleId)
    guard let rawMenuBar = axCopyAttribute(appElement, kAXMenuBarAttribute as String) else {
        throw DriverError.eventCreationFailed("App \(bundleId) exposes no AX menu bar")
    }
    return axKeyEquivalents(rawMenuBar as! AXUIElement)
}

// Passing waits took 7-63 ms (60 CI rounds, s-0ahn5a, 2026-11); the harness kills the driver at 15 s.
let frontmostTripwire: TimeInterval = 10

func waitForFrontmost(bundleId: String) throws {
    let loop = CFRunLoopGetCurrent()
    let center = NSWorkspace.shared.notificationCenter
    var activated = [String]()
    let observer = center.addObserver(forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main) { notification in
        let app = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
        activated.append(app?.bundleIdentifier ?? "")
        if frontmostBundleIdentifier() == bundleId { CFRunLoopStop(loop) }
    }
    defer { center.removeObserver(observer) }
    if frontmostBundleIdentifier() != bundleId { _ = CFRunLoopRunInMode(.defaultMode, frontmostTripwire, false) }
    let front = frontmostBundleIdentifier()
    if front != bundleId {
        throw DriverError.eventCreationFailed("\(bundleId) did not come to the front within \(Int(frontmostTripwire)) s: \(front) is in front; activated meanwhile: \(activated)")
    }
}

// The whole hidden_origin_escape step took 0.9-1.5 s when hides were not watched for a second (88 macOS CI runs, 2026-11).
let hideTripwire: TimeInterval = 12

func pressHideAndWatch(bundleId: String) throws -> [String: Any] {
    guard let app = findRunningApp(bundleId: bundleId) else {
        throw DriverError.appNotRunning(bundleId)
    }
    let loop = CFRunLoopGetCurrent()
    let center = NSWorkspace.shared.notificationCenter
    var events = [[String: Any]]()
    var sawHide = false
    var samplesTaken = false
    let pressedAt = ProcessInfo.processInfo.systemUptime
    func record(_ event: String, _ bundle: String) {
        let ms = Int((ProcessInfo.processInfo.systemUptime - pressedAt) * 1000)
        events.append(["ms": ms, "event": event, "bundleId": bundle, "frontmost": frontmostBundleIdentifier(), "hidden": app.isHidden])
    }
    let watched: [(NSNotification.Name, String)] = [
        (NSWorkspace.didHideApplicationNotification, "didHide"),
        (NSWorkspace.didUnhideApplicationNotification, "didUnhide"),
        (NSWorkspace.didActivateApplicationNotification, "didActivate"),
    ]
    let observers = watched.map { name, label in
        center.addObserver(forName: name, object: nil, queue: .main) { notification in
            let changed = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
            record(label, changed?.bundleIdentifier ?? "")
            if label == "didHide" && changed?.processIdentifier == app.processIdentifier { sawHide = true }
            if sawHide && samplesTaken { CFRunLoopStop(loop) }
        }
    }
    defer { observers.forEach(center.removeObserver) }
    let sampleSeconds = [0.05, 0.25, 1.0]
    for seconds in sampleSeconds {
        RunLoop.current.add(Timer(timeInterval: seconds, repeats: false) { _ in
            record("sample", "")
            samplesTaken = seconds == sampleSeconds.last
            if samplesTaken && (sawHide || app.isHidden) { CFRunLoopStop(loop) }
        }, forMode: .default)
    }
    record("press", bundleId)
    try postKeyCode(try virtualKeyCode(for: "h"), modifiers: ["command"])
    try awaitHIDDelivery()
    let remaining = hideTripwire - (ProcessInfo.processInfo.systemUptime - pressedAt)
    if !(samplesTaken && (sawHide || app.isHidden)) { _ = CFRunLoopRunInMode(.defaultMode, remaining, false) }
    record("end", "")
    return ["sawHide": sawHide, "hidden": app.isHidden, "events": events]
}

func frontmostBundleIdentifier() -> String {
    NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? ""
}

// Whether synthetic input can be delivered right now, and if not, why. Printed
// verbatim by the `display_state` command so a run can record what the display
// was doing without anyone having to reproduce it.
//
// `CGSSessionScreenIsLocked` is the reading that actually moves: it goes true
// the moment the display goes dark, well before any password grace period
// expires, so it covers display-off and a truly locked screen alike.
// `CGDisplayIsAsleep` was measured against `pmset displaysleepnow` on the
// built-in display and never flips, so it cannot carry this on its own; it
// stays as the signal for an external display that reports sleep properly.
struct DisplayState {
    var screenLocked: Bool
    var displayCount: Int
    var asleepCount: Int
    var awakeCount: Int { displayCount - asleepCount }

    var blockReason: String? {
        if screenLocked { return "the screen is locked or the display is off" }
        if displayCount == 0 { return "no display is active" }
        // Any awake display is enough: the app's window lives on one of them,
        // and a multi-display setup routinely sleeps the ones nobody is
        // looking at.
        if awakeCount == 0 { return "every display is asleep (\(displayCount))" }
        return nil
    }

    var asJSON: [String: Any] {
        [
            "screenLocked": screenLocked,
            "displayCount": displayCount,
            "asleepCount": asleepCount,
            "blockReason": blockReason ?? NSNull(),
        ]
    }
}

func readDisplayState() -> DisplayState {
    let session = CGSessionCopyCurrentDictionary() as? [String: Any]
    let locked = (session?["CGSSessionScreenIsLocked"] as? Bool) ?? false

    var displayCount: UInt32 = 0
    guard CGGetActiveDisplayList(0, nil, &displayCount) == .success, displayCount > 0 else {
        return DisplayState(screenLocked: locked, displayCount: 0, asleepCount: 0)
    }
    var displays = [CGDirectDisplayID](repeating: 0, count: Int(displayCount))
    guard CGGetActiveDisplayList(displayCount, &displays, &displayCount) == .success else {
        return DisplayState(screenLocked: locked, displayCount: 0, asleepCount: 0)
    }
    let asleep = displays.prefix(Int(displayCount)).filter { CGDisplayIsAsleep($0) != 0 }.count
    return DisplayState(screenLocked: locked, displayCount: Int(displayCount), asleepCount: asleep)
}

// A dark display accepts synthetic input without delivering it the way a live
// session does: the event reaches the app, but the window-server work the app's
// own handling depends on (menu-bar key equivalents, first responder,
// rendering) does not run, so only some of a scenario's keystrokes take effect.
// The scenario then fails on a product assertion that the product did not
// break. Three TERMINAL-BLOCK-COPY runs failed exactly that way on 2026-08-02
// between 22:31 and 22:35 local, inside a display-off window that `pmset -g log`
// records as 22:21:57 to 22:48:33: ⇧⌘C copied, and ⌘C — the one the native
// Edit > Copy item claims — silently did nothing, and the run could not capture
// a window screenshot either. The same scenario is green on the same build with
// the display awake. Refuse to post input instead of producing evidence nobody
// can trust.
func requireLiveDisplay() throws {
    if let reason = readDisplayState().blockReason {
        throw DriverError.displayUnavailable(reason)
    }
}

func ensureAccessibility(prompt: Bool) throws {
    let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: prompt] as CFDictionary
    guard AXIsProcessTrustedWithOptions(options) else {
        throw DriverError.accessibilityDenied
    }
}

// Resolves a single onscreen window owned by `bundleId`: filters by owner PID
// then, if `titleSubstring` is given, narrows to windows whose kCGWindowName
// contains it (case-insensitive). Among the remaining candidates, layer-0
// windows are preferred, then the largest by area — same ordering the driver
// has always used to pick "the" window when there is no title filter.
func resolveWindow(bundleId: String, titleSubstring: String? = nil) throws -> (CGWindowID, CGRect) {
    let pid = try runningPID(bundleId: bundleId)
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else {
        throw DriverError.eventCreationFailed("Failed to read window list.")
    }

    let candidates = windows
        .filter { (($0[kCGWindowOwnerPID as String] as? pid_t) ?? -1) == pid }
        .compactMap { entry -> (CGWindowID, CGRect, Int, String)? in
            guard let number = entry[kCGWindowNumber as String] as? CGWindowID else {
                return nil
            }
            let rect: CGRect = (entry[kCGWindowBounds as String] as? NSDictionary)
                .flatMap { CGRect(dictionaryRepresentation: $0) } ?? .zero
            let layer = (entry[kCGWindowLayer as String] as? Int) ?? 0
            let title = (entry[kCGWindowName as String] as? String) ?? ""
            return (number, rect, layer, title)
        }

    let filtered: [(CGWindowID, CGRect, Int, String)]
    if let titleSubstring, !titleSubstring.isEmpty {
        let needle = titleSubstring.lowercased()
        filtered = candidates.filter { $0.3.lowercased().contains(needle) }
    } else {
        filtered = candidates
    }

    let best = filtered.sorted {
        if $0.2 == 0 && $1.2 != 0 { return true }
        if $0.2 != 0 && $1.2 == 0 { return false }
        return ($0.1.width * $0.1.height) > ($1.1.width * $1.1.height)
    }.first

    guard let best else {
        if let titleSubstring, !titleSubstring.isEmpty {
            let seenTitles = candidates.map { $0.3.isEmpty ? "<untitled>" : $0.3 }
            throw DriverError.eventCreationFailed(
                "No onscreen window for \(bundleId) matching title \(titleSubstring.debugDescription); "
                    + "found titles: [\(seenTitles.joined(separator: ", "))]"
            )
        }
        throw DriverError.eventCreationFailed("No onscreen window for \(bundleId)")
    }
    return (best.0, best.1)
}

func quitAndWait(bundleId: String) throws {
    guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: bundleId).first else { return }
    let runLoop = CFRunLoopGetCurrent()
    var terminated = app.isTerminated
    let observer = app.observe(\.isTerminated, options: [.initial, .new]) { application, _ in
        if application.isTerminated { terminated = true; CFRunLoopStop(runLoop) }
    }
    defer { observer.invalidate() }
    if terminated { return }
    guard app.terminate() else { throw DriverError.eventCreationFailed("Application \(bundleId) refused to quit.") }
    while !terminated && !app.isTerminated { _ = RunLoop.current.run(mode: .default, before: .distantFuture) }
}

func windowStack() throws -> [[String: Any]] {
    guard let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
        throw DriverError.eventCreationFailed("Failed to read window stack.")
    }
    return windows.filter { (($0[kCGWindowLayer as String] as? Int) ?? 0) < CGWindowLevelForKey(.cursorWindow) }.compactMap { entry in
        guard let number = entry[kCGWindowNumber as String] as? CGWindowID,
              let bounds = entry[kCGWindowBounds as String] as? NSDictionary,
              let rect = CGRect(dictionaryRepresentation: bounds) else { return nil }
        let pid = entry[kCGWindowOwnerPID as String] as? pid_t ?? -1
        let bundle = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
        let systemOwner = entry[kCGWindowOwnerName as String] as? String == "WindowServer" ||
            ["com.apple.dock", "com.apple.systemuiserver", "com.apple.controlcenter", "com.apple.notificationcenterui"].contains(bundle)
        return ["id": number, "pid": entry[kCGWindowOwnerPID as String] ?? -1, "owner": entry[kCGWindowOwnerName as String] ?? "",
                "layer": entry[kCGWindowLayer as String] ?? 0, "alpha": entry[kCGWindowAlpha as String] ?? 1,
                "systemUI": systemOwner && ((entry[kCGWindowLayer as String] as? Int) ?? 0) >= CGWindowLevelForKey(.dockWindow),
                "x": rect.minX, "y": rect.minY, "width": rect.width, "height": rect.height]
    }
}

func mainWindowBounds(bundleId: String, titleSubstring: String? = nil) throws -> CGRect {
    try resolveWindow(bundleId: bundleId, titleSubstring: titleSubstring).1
}

// Return the CGWindowID of the resolved onscreen window owned by the bundle
// (see resolveWindow).
func mainWindowID(bundleId: String, titleSubstring: String? = nil) throws -> CGWindowID {
    try resolveWindow(bundleId: bundleId, titleSubstring: titleSubstring).0
}

// Enumerate every onscreen window owned by the bundle (not just the largest
// layer-0 one, unlike mainWindowID). Used by callers that need to find a
// specific window by title.
//
// kCGWindowName is only populated when this process has Screen Recording
// permission; without it the name is empty for every window. That is
// acceptable here — callers tolerate empty names and fall back to matching by
// other means (e.g. layer/size).
func listWindows(bundleId: String) throws -> [[String: Any]] {
    let pid = try runningPID(bundleId: bundleId)
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else {
        throw DriverError.eventCreationFailed("Failed to read window list.")
    }

    return windows
        .filter { (($0[kCGWindowOwnerPID as String] as? pid_t) ?? -1) == pid }
        .compactMap { entry -> [String: Any]? in
            guard let number = entry[kCGWindowNumber as String] as? CGWindowID else {
                return nil
            }
            let name = (entry[kCGWindowName as String] as? String) ?? ""
            let rect: CGRect = (entry[kCGWindowBounds as String] as? NSDictionary)
                .flatMap { CGRect(dictionaryRepresentation: $0) } ?? .zero
            let layer = (entry[kCGWindowLayer as String] as? Int) ?? 0
            return [
                "id": Int(number),
                "name": name,
                "x": Double(rect.origin.x),
                "y": Double(rect.origin.y),
                "width": Double(rect.width),
                "height": Double(rect.height),
                "layer": layer,
            ]
        }
}

func modifierFlags(_ modifiers: [String]) -> CGEventFlags {
    var flags: CGEventFlags = []
    for modifier in modifiers {
        switch modifier {
        case "command", "cmd", "meta":
            flags.insert(.maskCommand)
        case "option", "alt":
            flags.insert(.maskAlternate)
        case "shift":
            flags.insert(.maskShift)
        case "control", "ctrl":
            flags.insert(.maskControl)
        default:
            continue
        }
    }
    return flags
}

func virtualKeyCode(for key: String) throws -> CGKeyCode {
    let normalized = key.lowercased()
    let mapping: [String: CGKeyCode] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
        "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
        "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
        "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
        "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47,
        "tab": 48, "space": 49, "`": 50, "enter": 36, "return": 36, "escape": 53,
        "arrowleft": 123, "arrowright": 124, "arrowdown": 125, "arrowup": 126
    ]

    guard let code = mapping[normalized] else {
        throw DriverError.invalidArgument("Unsupported key for --key: \(key)")
    }
    return code
}

let hidTag = Int64(0x5143_4452) << 32 | Int64(UInt32(bitPattern: getpid()))
var hidPosted: Int64 = 0
var hidDelivered: Int64 = 0
var hidWatch: CFMachPort?
let hidDeliveryTripwire: TimeInterval = 10

func postHID(_ event: CGEvent) {
    if hidWatch == nil { hidWatch = watchHIDDelivery() }
    hidPosted += 1
    event.setIntegerValueField(.eventSourceUserData, value: hidTag &+ hidPosted)
    event.post(tap: .cghidEventTap)
    _ = CFRunLoopRunInMode(.defaultMode, 0, true)
}

func watchHIDDelivery() -> CFMachPort? {
    let mask = CGEventMask.max
    let callback: CGEventTapCallBack = { _, type, event, _ in
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let hidWatch { CGEvent.tapEnable(tap: hidWatch, enable: true) }
        } else {
            let seq = event.getIntegerValueField(.eventSourceUserData) &- hidTag
            if seq > 0 && seq <= hidPosted { hidDelivered = max(hidDelivered, seq) }
        }
        return Unmanaged.passUnretained(event)
    }
    guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly, eventsOfInterest: mask, callback: callback, userInfo: nil) else {
        return nil
    }
    CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(nil, tap, 0), .defaultMode)
    CGEvent.tapEnable(tap: tap, enable: true)
    return tap
}

func awaitHIDDelivery() throws {
    guard hidPosted > 0 else { return }
    guard hidWatch != nil else {
        throw DriverError.eventCreationFailed("Could not watch the session's events, so posted input may be dropped when the driver exits.")
    }
    let deadline = Date().addingTimeInterval(hidDeliveryTripwire)
    while hidDelivered < hidPosted {
        if Date() >= deadline {
            throw DriverError.eventCreationFailed("The window server delivered \(hidDelivered) of \(hidPosted) posted events within \(Int(hidDeliveryTripwire)) s.")
        }
        _ = CFRunLoopRunInMode(.defaultMode, 0.05, true)
    }
}

func postKeyCode(_ keyCode: CGKeyCode, modifiers: [String], targetPid: pid_t? = nil) throws {
    let flags = modifierFlags(modifiers)
    guard let keyDown = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: true),
          let keyUp = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: false) else {
        throw DriverError.eventCreationFailed("Failed to create keyboard events for keycode \(keyCode)")
    }
    keyDown.flags = flags
    keyUp.flags = flags
    if let targetPid {
        keyDown.postToPid(targetPid)
    } else {
        postHID(keyDown)
    }
    Thread.sleep(forTimeInterval: 0.02)
    if let targetPid {
        keyUp.postToPid(targetPid)
    } else {
        postHID(keyUp)
        try releaseModifiers(flags)
    }
}

func pressModifiers(_ wanted: CGEventFlags) throws {
    let keys: [(CGEventFlags, CGKeyCode)] = [(.maskCommand, 55), (.maskShift, 56), (.maskAlternate, 58), (.maskControl, 59)]
    var held: CGEventFlags = []
    for (flag, keyCode) in keys where wanted.contains(flag) {
        held.insert(flag)
        guard let press = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: true) else {
            throw DriverError.eventCreationFailed("Failed to create a modifier press for keycode \(keyCode)")
        }
        press.type = .flagsChanged
        press.flags = held
        postHID(press)
    }
}

func releaseModifiers(_ held: CGEventFlags) throws {
    let keys: [(CGEventFlags, CGKeyCode)] = [(.maskCommand, 55), (.maskShift, 56), (.maskAlternate, 58), (.maskControl, 59)]
    var remaining = held
    for (flag, keyCode) in keys where remaining.contains(flag) {
        remaining.remove(flag)
        guard let release = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: false) else {
            throw DriverError.eventCreationFailed("Failed to create a modifier release for keycode \(keyCode)")
        }
        release.type = .flagsChanged
        release.flags = remaining
        postHID(release)
    }
}

func keystroke(for character: Character) throws -> (CGKeyCode, [String]) {
    switch character {
    case "a": return (0, [])
    case "b": return (11, [])
    case "c": return (8, [])
    case "d": return (2, [])
    case "e": return (14, [])
    case "f": return (3, [])
    case "g": return (5, [])
    case "h": return (4, [])
    case "i": return (34, [])
    case "j": return (38, [])
    case "k": return (40, [])
    case "l": return (37, [])
    case "m": return (46, [])
    case "n": return (45, [])
    case "o": return (31, [])
    case "p": return (35, [])
    case "q": return (12, [])
    case "r": return (15, [])
    case "s": return (1, [])
    case "t": return (17, [])
    case "u": return (32, [])
    case "v": return (9, [])
    case "w": return (13, [])
    case "x": return (7, [])
    case "y": return (16, [])
    case "z": return (6, [])
    case "A": return (0, ["shift"])
    case "B": return (11, ["shift"])
    case "C": return (8, ["shift"])
    case "D": return (2, ["shift"])
    case "E": return (14, ["shift"])
    case "F": return (3, ["shift"])
    case "G": return (5, ["shift"])
    case "H": return (4, ["shift"])
    case "I": return (34, ["shift"])
    case "J": return (38, ["shift"])
    case "K": return (40, ["shift"])
    case "L": return (37, ["shift"])
    case "M": return (46, ["shift"])
    case "N": return (45, ["shift"])
    case "O": return (31, ["shift"])
    case "P": return (35, ["shift"])
    case "Q": return (12, ["shift"])
    case "R": return (15, ["shift"])
    case "S": return (1, ["shift"])
    case "T": return (17, ["shift"])
    case "U": return (32, ["shift"])
    case "V": return (9, ["shift"])
    case "W": return (13, ["shift"])
    case "X": return (7, ["shift"])
    case "Y": return (16, ["shift"])
    case "Z": return (6, ["shift"])
    case "0": return (29, [])
    case "1": return (18, [])
    case "2": return (19, [])
    case "3": return (20, [])
    case "4": return (21, [])
    case "5": return (23, [])
    case "6": return (22, [])
    case "7": return (26, [])
    case "8": return (28, [])
    case "9": return (25, [])
    case " ": return (49, [])
    case "-": return (27, [])
    case "_": return (27, ["shift"])
    case "=": return (24, [])
    case "+": return (24, ["shift"])
    case "/": return (44, [])
    case "?": return (44, ["shift"])
    case ".": return (47, [])
    case ">": return (47, ["shift"])
    case ",": return (43, [])
    case "<": return (43, ["shift"])
    case ";": return (41, [])
    case ":": return (41, ["shift"])
    case "'": return (39, [])
    case "\"": return (39, ["shift"])
    case "[": return (33, [])
    case "{": return (33, ["shift"])
    case "]": return (30, [])
    case "}": return (30, ["shift"])
    case "\\": return (42, [])
    case "|": return (42, ["shift"])
    case "`": return (50, [])
    case "~": return (50, ["shift"])
    case "!": return (18, ["shift"])
    case "@": return (19, ["shift"])
    case "#": return (20, ["shift"])
    case "$": return (21, ["shift"])
    case "%": return (23, ["shift"])
    case "^": return (22, ["shift"])
    case "&": return (26, ["shift"])
    case "*": return (28, ["shift"])
    case "(": return (25, ["shift"])
    case ")": return (29, ["shift"])
    default:
        throw DriverError.invalidArgument("Unsupported text character for keycode typing: \(character)")
    }
}

func postTypedText(_ text: String) throws {
    for character in text {
        let (code, modifiers) = try keystroke(for: character)
        try postKeyCode(code, modifiers: modifiers)
    }
}

func postText(_ text: String) throws {
    let pasteboard = NSPasteboard.general
    let previousString = pasteboard.string(forType: .string)
    let pasteRestoreDelay: TimeInterval = 0.3

    pasteboard.clearContents()
    guard pasteboard.setString(text, forType: .string) else {
        throw DriverError.eventCreationFailed("Failed to stage text on the system pasteboard.")
    }

    do {
        try postKeyCode(try virtualKeyCode(for: "v"), modifiers: ["command"])
        try awaitHIDDelivery()
        // AppKit paste dispatch is asynchronous; keep the staged contents alive
        // long enough for the target terminal to consume the paste payload.
        Thread.sleep(forTimeInterval: pasteRestoreDelay)
    } catch {
        if let previousString {
            pasteboard.clearContents()
            _ = pasteboard.setString(previousString, forType: .string)
        } else {
            pasteboard.clearContents()
        }
        throw error
    }

    if let previousString {
        pasteboard.clearContents()
        _ = pasteboard.setString(previousString, forType: .string)
    } else {
        pasteboard.clearContents()
    }
}

// Reposition the first AX window so only `visiblePx` pixels remain on-screen at
// the right edge of the main display; the rest extends off the right side. Used
// by the harness to keep attn visible while occupying a narrow strip instead of
// the full display.
func windowPark(bundleId: String, visiblePx: Int, titleSubstring: String? = nil) throws {
    let (_, appElement) = try axApplication(bundleId: bundleId)
    guard let raw = axCopyAttribute(appElement, kAXWindowsAttribute as String),
          let windows = raw as? [AXUIElement],
          !windows.isEmpty
    else {
        throw DriverError.eventCreationFailed("No AX windows for \(bundleId)")
    }

    // A title filter here narrows among the windows Accessibility sees, and
    // fails loudly on a typo rather than silently parking the wrong window.
    let window: AXUIElement
    if let titleSubstring, !titleSubstring.isEmpty {
        let needle = titleSubstring.lowercased()
        guard let match = windows.first(where: { (axTitle($0) ?? "").lowercased().contains(needle) }) else {
            let seenTitles = windows.map { axTitle($0) ?? "<untitled>" }
            throw DriverError.eventCreationFailed(
                "No AX window for \(bundleId) matching title \(titleSubstring.debugDescription); "
                    + "found titles: [\(seenTitles.joined(separator: ", "))]"
            )
        }
        window = match
    } else {
        window = windows[0]
    }

    var size = CGSize(width: 0, height: 0)
    if let sizeRef = axCopyAttribute(window, kAXSizeAttribute as String) {
        let axSize = sizeRef as! AXValue
        AXValueGetValue(axSize, .cgSize, &size)
    }
    var curPos = CGPoint(x: 0, y: 0)
    if let posRef = axCopyAttribute(window, kAXPositionAttribute as String) {
        let axPos = posRef as! AXValue
        AXValueGetValue(axPos, .cgPoint, &curPos)
    }

    guard let screen = NSScreen.main else {
        throw DriverError.eventCreationFailed("No main screen")
    }
    let screenFrame = screen.frame

    // AX window positions are in top-left screen coordinates, same as
    // CGWindowList. Include screenFrame.origin so the math works on multi-
    // monitor setups where the main display isn't anchored at (0, 0).
    let newX = screenFrame.origin.x + screenFrame.width - CGFloat(visiblePx)
    let newY = screenFrame.origin.y + max(0, (screenFrame.height - size.height) / 2)
    var newPos = CGPoint(x: newX, y: newY)
    guard let posValue = AXValueCreate(.cgPoint, &newPos) else {
        throw DriverError.eventCreationFailed("Failed to create AXValue for position")
    }
    let status = AXUIElementSetAttributeValue(window, kAXPositionAttribute as CFString, posValue)
    guard status == .success else {
        throw DriverError.eventCreationFailed(
            "AXUIElementSetAttributeValue(position) failed: status=\(status.rawValue)"
        )
    }
    print("screen=\(Int(screenFrame.width))x\(Int(screenFrame.height)) win=\(Int(size.width))x\(Int(size.height)) from=\(Int(curPos.x)),\(Int(curPos.y)) to=\(Int(newX)),\(Int(newY))")
}

// Every screen's frame in points, with the origin at the primary screen's top-left corner, as
// window positions are given.
func screenFrames() throws -> [[String: CGFloat]] {
    guard let primaryHeight = NSScreen.screens.first?.frame.height else {
        throw DriverError.eventCreationFailed("No screen")
    }
    return NSScreen.screens.map {
        ["x": $0.frame.minX, "y": primaryHeight - $0.frame.maxY, "width": $0.frame.width, "height": $0.frame.height]
    }
}

func clickWindow(bundleId: String, relativeX: Double, relativeY: Double, button: CGMouseButton = .left, titleSubstring: String? = nil, flags: CGEventFlags = []) throws {
    let bounds = try mainWindowBounds(bundleId: bundleId, titleSubstring: titleSubstring)
    let clampedX = min(max(relativeX, 0), 1)
    let clampedY = min(max(relativeY, 0), 1)
    let point = CGPoint(
        x: bounds.origin.x + bounds.width * clampedX,
        y: bounds.origin.y + bounds.height * clampedY
    )

    let (downType, upType): (CGEventType, CGEventType) = switch button {
    case .left: (.leftMouseDown, .leftMouseUp)
    case .right: (.rightMouseDown, .rightMouseUp)
    default: (.otherMouseDown, .otherMouseUp)
    }
    guard let move = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: button),
          let down = CGEvent(mouseEventSource: nil, mouseType: downType, mouseCursorPosition: point, mouseButton: button),
          let up = CGEvent(mouseEventSource: nil, mouseType: upType, mouseCursorPosition: point, mouseButton: button) else {
        throw DriverError.eventCreationFailed("Failed to create mouse events.")
    }
    down.flags = flags
    up.flags = flags

    try pressModifiers(flags)
    postHID(move)
    Thread.sleep(forTimeInterval: 0.02)
    postHID(down)
    Thread.sleep(forTimeInterval: 0.02)
    postHID(up)
    try releaseModifiers(flags)
}

func pinPointerToTopEdgeOfMainDisplay() throws -> String {
    let display = CGDisplayBounds(CGMainDisplayID())
    let top = CGPoint(x: display.midX, y: display.minY)
    let warped = CGWarpMouseCursorPosition(top)
    guard warped == .success else {
        throw DriverError.eventCreationFailed("Failed to move the pointer to the top edge: CGError \(warped.rawValue).")
    }
    let pointer = NSEvent.mouseLocation
    let screens = NSScreen.screens.map { screen in
        let visible = screen.visibleFrame
        return "{\"x\":\(screen.frame.minX),\"y\":\(screen.frame.minY),\"width\":\(screen.frame.width),\"height\":\(screen.frame.height)," +
            "\"visible\":{\"x\":\(visible.minX),\"y\":\(visible.minY),\"width\":\(visible.width),\"height\":\(visible.height)}}"
    }
    return "{\"pointer\":{\"x\":\(pointer.x),\"y\":\(pointer.y)},\"screens\":[\(screens.joined(separator: ","))]}"
}

func axFrame(_ window: AXUIElement) -> CGRect {
    var origin = CGPoint.zero, size = CGSize.zero
    if let value = axCopyAttribute(window, kAXPositionAttribute as String) { AXValueGetValue(value as! AXValue, .cgPoint, &origin) }
    if let value = axCopyAttribute(window, kAXSizeAttribute as String) { AXValueGetValue(value as! AXValue, .cgSize, &size) }
    return CGRect(origin: origin, size: size)
}

final class FrameWatch {
    let window: AXUIElement
    let centre: CGPoint
    var frame: CGRect
    init(window: AXUIElement, centre: CGPoint) {
        self.window = window
        self.centre = centre
        frame = axFrame(window)
    }
    var centred: Bool { abs(frame.midX - centre.x) <= 1 && abs(frame.midY - centre.y) <= 1 }
}

// Measured on 2026-11-16 in the macOS VM: the native Quick Capture panel was in its place
// when its opening was reported, so the wait took 0 ms. The limit stays under the 5 s a
// driver capture may run, so a window that has not arrived reports where it is.
let WINDOW_CENTRE_LIMIT_SECONDS = 3.0

func waitForWindowCentre(bundleId: String, titleSubstring: String, centre: CGPoint) throws -> String {
    let (pid, app) = try axApplication(bundleId: bundleId)
    let needle = titleSubstring.lowercased()
    guard let window = (axCopyAttribute(app, kAXWindowsAttribute as String) as? [AXUIElement])?
        .first(where: { (axTitle($0) ?? "").lowercased().contains(needle) }) else {
        throw DriverError.eventCreationFailed("No AX window for \(bundleId) matching title \(titleSubstring.debugDescription)")
    }
    let watch = FrameWatch(window: window, centre: centre)
    let started = Date()
    var observer: AXObserver?
    let changed: AXObserverCallback = { _, _, _, refcon in
        let watch = Unmanaged<FrameWatch>.fromOpaque(refcon!).takeUnretainedValue()
        watch.frame = axFrame(watch.window)
        if watch.centred { CFRunLoopStop(CFRunLoopGetCurrent()) }
    }
    guard AXObserverCreate(pid, changed, &observer) == .success, let observer else {
        throw DriverError.eventCreationFailed("Could not observe \(bundleId)'s windows")
    }
    let refcon = Unmanaged.passUnretained(watch).toOpaque()
    for notification in [kAXMovedNotification, kAXResizedNotification] {
        AXObserverAddNotification(observer, window, notification as CFString, refcon)
    }
    CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), .defaultMode)
    watch.frame = axFrame(window)
    let deadline = started.addingTimeInterval(WINDOW_CENTRE_LIMIT_SECONDS)
    while !watch.centred && Date() < deadline {
        _ = CFRunLoopRunInMode(.defaultMode, deadline.timeIntervalSinceNow, false)
    }
    withExtendedLifetime(watch) {}
    let frame = watch.frame
    let report = "{\"frame\":{\"x\":\(frame.minX),\"y\":\(frame.minY),\"width\":\(frame.width),\"height\":\(frame.height)},\"waitedMs\":\(Int(Date().timeIntervalSince(started) * 1000))}"
    guard watch.centred else {
        throw DriverError.eventCreationFailed("The window \(titleSubstring.debugDescription) did not centre on \(centre.x),\(centre.y) within \(WINDOW_CENTRE_LIMIT_SECONDS) s: \(report)")
    }
    return report
}

func movePointerInWindow(bundleId: String, relativeX: Double, relativeY: Double, titleSubstring: String? = nil) throws {
    let bounds = try mainWindowBounds(bundleId: bundleId, titleSubstring: titleSubstring)
    let target = CGPoint(
        x: bounds.origin.x + bounds.width * min(max(relativeX, 0), 1),
        y: bounds.origin.y + bounds.height * min(max(relativeY, 0), 1)
    )
    let start = CGEvent(source: nil)?.location ?? target
    // WebKit may coalesce a single teleported mouseMoved event. A short stream
    // follows the same physical path a real mouse or trackpad would and makes
    // this command suitable for testing movement itself, not just hover state.
    for i in 1...6 {
        let progress = Double(i) / 6.0
        let point = CGPoint(
            x: start.x + (target.x - start.x) * progress,
            y: start.y + (target.y - start.y) * progress
        )
        guard let move = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left) else {
            throw DriverError.eventCreationFailed("Failed to create mouse move event.")
        }
        postHID(move)
        Thread.sleep(forTimeInterval: 0.016)
    }
}

// Presses the left button at (relativeX, relativeY), drags to
// (toRelativeX, toRelativeY) in `steps` interpolated leftMouseDragged events
// ~16ms apart (WebKit ignores teleporting drags for text selection), and
// releases. Same 0..1 window-relative semantics as clickWindow.
func dragWindow(
    bundleId: String,
    relativeX: Double,
    relativeY: Double,
    toRelativeX: Double,
    toRelativeY: Double,
    steps: Int,
    titleSubstring: String? = nil,
    targetBundleId: String? = nil
) throws {
    let bounds = try mainWindowBounds(bundleId: bundleId, titleSubstring: titleSubstring)
    let targetBounds = try targetBundleId.map { try mainWindowBounds(bundleId: $0, titleSubstring: "Quick Capture") } ?? bounds
    func point(_ rx: Double, _ ry: Double) -> CGPoint {
        CGPoint(
            x: bounds.origin.x + bounds.width * min(max(rx, 0), 1),
            y: bounds.origin.y + bounds.height * min(max(ry, 0), 1)
        )
    }
    let from = point(relativeX, relativeY)
    let to = CGPoint(x: targetBounds.origin.x + targetBounds.width * toRelativeX, y: targetBounds.origin.y + targetBounds.height * toRelativeY)
    let stepCount = max(steps, 2)

    guard let move = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: from, mouseButton: .left),
          let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: from, mouseButton: .left),
          let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: to, mouseButton: .left) else {
        throw DriverError.eventCreationFailed("Failed to create mouse events.")
    }
    down.setIntegerValueField(.mouseEventClickState, value: 1)
    up.setIntegerValueField(.mouseEventClickState, value: 1)
    postHID(move)
    Thread.sleep(forTimeInterval: 0.02)
    postHID(down)
    Thread.sleep(forTimeInterval: 0.05)
    for i in 1...stepCount {
        let t = Double(i) / Double(stepCount)
        let p = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
        guard let dragEvent = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: p, mouseButton: .left) else {
            throw DriverError.eventCreationFailed("Failed to create drag event.")
        }
        dragEvent.setIntegerValueField(.mouseEventClickState, value: 1)
        postHID(dragEvent)
        Thread.sleep(forTimeInterval: 0.016)
    }
    Thread.sleep(forTimeInterval: 0.05)
    postHID(up)
}

do {
    let options = try parseOptions()

    // Every command that posts synthetic input needs a live display, including
    // `drag` (which never activates) and `activate` itself — failing on the
    // scenario's first driver call is the clearest place to say so. AX-based
    // and observation-only commands work fine against a sleeping display and
    // are deliberately left alone.
    switch options.command {
    case "activate", "text", "key", "keycode", "global_key", "global_text", "global_capture", "hide", "pointer_top_edge", "drag_between", "move", "click", "right_click", "middle_click", "drag":
        try requireLiveDisplay()
    default:
        break
    }

    // HID-based commands must run against a frontmost app; AX-based and
    // observation-only commands must NOT activate (that is the whole point).
    switch options.command {
    case "activate":
        try activateApp(bundleId: options.bundleId)
    case "text", "key", "keycode", "move", "click", "right_click", "middle_click":
        if options.activates {
            try activateApp(bundleId: options.bundleId)
        }
    default:
        break
    }

    switch options.command {
    case "activate":
        break
    case "activate_background":
        // Resolve the app without changing frontmost. If the app is not
        // running, surface a clear error; otherwise this is a no-op.
        _ = try axApplication(bundleId: options.bundleId)
    case "quit_wait":
        try quitAndWait(bundleId: options.bundleId)
    case "permissions":
        print("{\"accessibility\":\(AXIsProcessTrusted()),\"screenCapture\":\(CGPreflightScreenCaptureAccess())}")
    case "wait_frontmost":
        try waitForFrontmost(bundleId: options.bundleId)
        print(frontmostBundleIdentifier())
    case "hide":
        try ensureAccessibility(prompt: options.promptAccessibility)
        let data = try JSONSerialization.data(withJSONObject: pressHideAndWatch(bundleId: options.bundleId), options: [.sortedKeys])
        print(String(data: data, encoding: .utf8) ?? "{}")
    case "hidden":
        guard let app = findRunningApp(bundleId: options.bundleId) else {
            throw DriverError.appNotRunning(options.bundleId)
        }
        print(app.isHidden)
    case "frontmost":
        print(frontmostBundleIdentifier())
    case "display_state":
        let data = try JSONSerialization.data(withJSONObject: readDisplayState().asJSON, options: [.sortedKeys])
        print(String(data: data, encoding: .utf8) ?? "{}")
    case "windowid":
        let wid = try mainWindowID(bundleId: options.bundleId, titleSubstring: options.windowTitle)
        print(wid)
    case "windowlist":
        let windows = try listWindows(bundleId: options.bundleId)
        let data = try JSONSerialization.data(withJSONObject: windows, options: [])
        print(String(data: data, encoding: .utf8) ?? "[]")
    case "windowstack":
        let data = try JSONSerialization.data(withJSONObject: windowStack(), options: [.sortedKeys])
        print(String(data: data, encoding: .utf8) ?? "[]")
    case "menu":
        try ensureAccessibility(prompt: options.promptAccessibility)
        try axPressMenuItem(bundleId: options.bundleId, path: options.menuPath)
    case "menu_keys":
        try ensureAccessibility(prompt: options.promptAccessibility)
        let keys = try axMenuKeys(bundleId: options.bundleId)
        let data = try JSONSerialization.data(withJSONObject: keys, options: [.sortedKeys])
        print(String(data: data, encoding: .utf8) ?? "[]")
    case "text":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let text = options.text else {
            throw DriverError.invalidArgument("Missing --text value")
        }
        try postText(text)
    case "global_capture":
        try ensureAccessibility(prompt: options.promptAccessibility)
        let postedAtMs = Int64(Date().timeIntervalSince1970 * 1000)
        try postKeyCode(try virtualKeyCode(for: options.key ?? "space"), modifiers: options.modifiers.isEmpty ? ["control", "option"] : options.modifiers)
        print("{\"postedAtMs\":\(postedAtMs)}")
    case "pointer_top_edge":
        try ensureAccessibility(prompt: options.promptAccessibility)
        print(try pinPointerToTopEdgeOfMainDisplay())
    case "wait_window_centre":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let centre = options.centre, let title = options.windowTitle else {
            throw DriverError.invalidArgument("wait_window_centre needs --window-title and --centre")
        }
        print(try waitForWindowCentre(bundleId: options.bundleId, titleSubstring: title, centre: centre))
    case "drag_between":
        try ensureAccessibility(prompt: options.promptAccessibility)
        try dragWindow(bundleId: options.bundleId, relativeX: options.relativeX ?? 0.5, relativeY: options.relativeY ?? 0.5, toRelativeX: 0.5, toRelativeY: 0.5, steps: 30, targetBundleId: options.text)
    case "global_text":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let text = options.text else { throw DriverError.invalidArgument("Missing --text") }
        try postTypedText(text)
    case "global_key":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let key = options.key else { throw DriverError.invalidArgument("Missing --key") }
        try postKeyCode(try virtualKeyCode(for: key), modifiers: options.modifiers)
    case "key":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let key = options.key else {
            throw DriverError.invalidArgument("Missing --key value")
        }
        try postKeyCode(try virtualKeyCode(for: key), modifiers: options.modifiers, targetPid: try runningPID(bundleId: options.bundleId))
    case "keycode":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let keyCode = options.keyCode else {
            throw DriverError.invalidArgument("Missing --key-code value")
        }
        try postKeyCode(CGKeyCode(keyCode), modifiers: options.modifiers, targetPid: try runningPID(bundleId: options.bundleId))
    case "move":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let relativeX = options.relativeX, let relativeY = options.relativeY else {
            throw DriverError.invalidArgument("Missing --relative-x/--relative-y for move")
        }
        try movePointerInWindow(bundleId: options.bundleId, relativeX: relativeX, relativeY: relativeY, titleSubstring: options.windowTitle)
    case "click":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let relativeX = options.relativeX, let relativeY = options.relativeY else {
            throw DriverError.invalidArgument("Missing --relative-x/--relative-y for click")
        }
        try clickWindow(bundleId: options.bundleId, relativeX: relativeX, relativeY: relativeY, titleSubstring: options.windowTitle, flags: modifierFlags(options.modifiers))
    case "right_click":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let relativeX = options.relativeX, let relativeY = options.relativeY else {
            throw DriverError.invalidArgument("Missing --relative-x/--relative-y for right_click")
        }
        try clickWindow(bundleId: options.bundleId, relativeX: relativeX, relativeY: relativeY, button: .right, titleSubstring: options.windowTitle, flags: modifierFlags(options.modifiers))
    case "middle_click":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let relativeX = options.relativeX, let relativeY = options.relativeY else {
            throw DriverError.invalidArgument("Missing --relative-x/--relative-y for middle_click")
        }
        try clickWindow(bundleId: options.bundleId, relativeX: relativeX, relativeY: relativeY, button: .center, titleSubstring: options.windowTitle, flags: modifierFlags(options.modifiers))
    case "drag":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let relativeX = options.relativeX, let relativeY = options.relativeY,
              let toRelativeX = options.toRelativeX, let toRelativeY = options.toRelativeY else {
            throw DriverError.invalidArgument("Missing --relative-x/--relative-y/--to-relative-x/--to-relative-y for drag")
        }
        try dragWindow(
            bundleId: options.bundleId,
            relativeX: relativeX,
            relativeY: relativeY,
            toRelativeX: toRelativeX,
            toRelativeY: toRelativeY,
            steps: max(options.steps, 12),
            titleSubstring: options.windowTitle
        )
    case "window_park":
        try ensureAccessibility(prompt: options.promptAccessibility)
        guard let visiblePx = options.visiblePx else {
            throw DriverError.invalidArgument("Missing --visible-px for window_park")
        }
        try windowPark(bundleId: options.bundleId, visiblePx: visiblePx, titleSubstring: options.windowTitle)
    case "screens":
        let data = try JSONSerialization.data(withJSONObject: screenFrames(), options: [.sortedKeys])
        print(String(data: data, encoding: .utf8) ?? "[]")
    default:
        throw DriverError.invalidArgument("Unsupported command")
    }
    try awaitHIDDelivery()
} catch let error as DriverError {
    fputs("[RealAppHarness] \(error.description)\n", stderr)
    exit(1)
} catch {
    fputs("[RealAppHarness] \(error.localizedDescription)\n", stderr)
    exit(1)
}
