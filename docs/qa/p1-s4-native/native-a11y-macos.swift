import AppKit
import ApplicationServices
import Foundation

// Read and operate only the accessibility tree of the launched test process.
// Never request Accessibility or Screen Recording permissions.
func fail(_ message: String, _ code: Int32 = 2) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(code)
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func text(_ element: AXUIElement, _ name: String) -> String {
    attribute(element, name) as? String ?? ""
}

let args = CommandLine.arguments
if args.count == 2 && args[1] == "trust-check" {
    guard AXIsProcessTrusted() else { fail("Accessibility trust unavailable; no permission requested or modified") }
    print("trusted")
    exit(0)
}
guard args.count == 3 || args.count == 4,
      let pid = Int32(args[2]), pid > 0,
      ["list", "invoke", "activate-window", "key", "capture"].contains(args[1])
else { fail("usage: list PID | invoke PID ID | activate-window PID | key PID KEY | capture PID PATH") }
guard AXIsProcessTrusted() else { fail("Accessibility trust unavailable; no permission requested or modified") }
let app = AXUIElementCreateApplication(pid)
guard let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement],
      !windows.isEmpty else { fail("No accessible window for test process", 3) }
guard windows.count == 1 else { fail("Expected exactly one accessible test window") }

// The raw test executable is not launched through Finder. AXPress can
// succeed against an inactive/occluded window while GPUI's display link
// is paused and the published AX tree remains stale. Activate only the
// process we launched, once during setup, and measure actual OS focus.
// This does not grant TCC permissions or invoke any product action.
func windowState() -> [String: Any] {
    let frontmost = NSWorkspace.shared.frontmostApplication?.processIdentifier
    let active = NSRunningApplication(processIdentifier: pid)?.isActive ?? false
    let focused = attribute(app, kAXFocusedWindowAttribute).map {
        CFEqual($0, windows[0])
    } ?? false
    return [
        "pid": Int(pid),
        "frontmost_pid": Int(frontmost ?? 0),
        "application_active": active,
        "window_focused": focused,
    ]
}

func isFocused(_ state: [String: Any]) -> Bool {
    state["frontmost_pid"] as? Int == Int(pid)
        && state["application_active"] as? Bool == true
        && state["window_focused"] as? Bool == true
}

if args[1] == "activate-window" {
    guard args.count == 3 else { fail("Unexpected argument") }
    guard NSRunningApplication(processIdentifier: pid) != nil else {
        fail("Test process has no NSRunningApplication", 3)
    }
    let before = windowState()
    // AXFrontmost and AXRaise use the helper's existing AX trust. Do not
    // use synthetic keyboard/mouse input or grant additional permissions.
    let requested = !isFocused(before)
    let frontmostResult = requested ? AXUIElementSetAttributeValue(
        app, kAXFrontmostAttribute as CFString, kCFBooleanTrue
    ) : .success
    let raiseResult = requested
        ? AXUIElementPerformAction(windows[0], kAXRaiseAction as CFString) : .success
    let deadline = ProcessInfo.processInfo.systemUptime + 10.0
    var after = windowState()
    while !isFocused(after) && ProcessInfo.processInfo.systemUptime < deadline {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
        after = windowState()
    }
    let data = try JSONSerialization.data(withJSONObject: [
        "before": before,
        "after": after,
        "activation_requested": requested,
        "frontmost_result": requested ? Int(frontmostResult.rawValue) as Any : NSNull(),
        "raise_result": requested ? Int(raiseResult.rawValue) as Any : NSNull(),
    ], options: [.sortedKeys])
    // Preserve the actual result even when activation was refused.
    print(String(decoding: data, as: UTF8.self))
    exit(0)
}

// Keyboard input is restricted to the launched foreground fixture. The
// existing hosted picker harness established native session event delivery;
// interactive hosts use PID delivery and never receive session-wide keys.
let environment = ProcessInfo.processInfo.environment
let hosted = environment["GITHUB_ACTIONS"] == "true" &&
    environment["RUNNER_ENVIRONMENT"] == "github-hosted" &&
    environment["RUNNER_OS"] == "macOS"
if args[1] == "key" {
    let keys: [String: CGKeyCode] = ["down": 125, "up": 126, "enter": 36, "escape": 53]
    guard args.count == 4, let code = keys[args[3]],
          isFocused(windowState()), CGPreflightPostEventAccess(),
          let source = CGEventSource(stateID: hosted ? .combinedSessionState : .privateState),
          let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
    else { fail("Native key input unavailable or target not foreground") }
    down.flags = []
    up.flags = []
    guard isFocused(windowState()) else { fail("Focus changed before key input") }
    if hosted {
        down.post(tap: .cgSessionEventTap)
        up.post(tap: .cgSessionEventTap)
    } else {
        down.postToPid(pid)
        up.postToPid(pid)
    }
    guard isFocused(windowState()) else { fail("Focus changed after key input") }
    print("keyed")
    exit(0)
}
if args[1] == "capture" {
    // Never request screen recording access or capture the whole desktop.
    // Only capture the unique, on-screen, layer-zero window owned by PID.
    guard hosted, args.count == 4, args[3].hasPrefix("/"),
          !FileManager.default.fileExists(atPath: args[3]),
          isFocused(windowState()) else { fail("Capture requires the disposable foreground fixture") }
    guard CGPreflightScreenCaptureAccess() else {
        fail("Existing Screen Recording permission unavailable; no permission changed")
    }
    guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                kCGNullWindowID) as? [[String: Any]]
    else { fail("Native window list unavailable") }
    let owned = info.filter {
        ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid &&
        ($0[kCGWindowLayer as String] as? NSNumber)?.intValue == 0
    }
    guard owned.count == 1,
          let number = owned[0][kCGWindowNumber as String] as? NSNumber
    else { fail("Expected exactly one owned visible native window for capture") }
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    process.arguments = ["-x", "-o", "-t", "png", "-l" + number.stringValue, args[3]]
    try process.run()
    process.waitUntilExit()
    guard process.terminationStatus == 0, isFocused(windowState()),
          let data = try? Data(contentsOf: URL(fileURLWithPath: args[3])),
          let bitmap = NSBitmapImageRep(data: data),
          bitmap.pixelsWide >= 600, bitmap.pixelsHigh >= 400
    else { fail("Native window capture failed") }
    var colors = Set<String>()
    for y in 1...15 {
        for x in 1...15 {
            if let color = bitmap.colorAt(x: bitmap.pixelsWide * x / 16,
                                          y: bitmap.pixelsHigh * y / 16)?.usingColorSpace(.deviceRGB) {
                colors.insert("\(Int(color.redComponent * 31)):\(Int(color.greenComponent * 31)):\(Int(color.blueComponent * 31))")
            }
        }
    }
    guard colors.count >= 5 else { fail("Blank native window capture") }
    let result = try JSONSerialization.data(withJSONObject: [
        "pid": Int(pid), "window_id": number, "width": bitmap.pixelsWide,
        "height": bitmap.pixelsHigh, "method": "macOS owned-window screencapture",
        "window_state": windowState(), "sample_colors": colors.count,
    ], options: [.sortedKeys])
    print(String(decoding: result, as: UTF8.self))
    exit(0)
}

// Observe actual OS accessibility focus through the app, window and
// system-wide AX routes, and the individual nodes' AXFocused property.
// Some AppKit host/window combinations do not forward the app-level
// attribute to the AccessKit content view. Never set focus from the helper.
func focusObservation(_ source: AXUIElement) -> [String: Any] {
    var value: CFTypeRef?
    let result = AXUIElementCopyAttributeValue(
        source, kAXFocusedUIElementAttribute as CFString, &value)
    guard result == .success, let focused = value,
          CFGetTypeID(focused) == AXUIElementGetTypeID() else {
        return ["result": Int(result.rawValue), "id": "", "pid": 0, "role": ""]
    }
    let element = focused as! AXUIElement
    var owner: pid_t = 0
    _ = AXUIElementGetPid(element, &owner)
    return [
        "result": Int(result.rawValue),
        "id": text(element, kAXIdentifierAttribute),
        "pid": Int(owner),
        "role": text(element, kAXRoleAttribute),
    ]
}

var nodes: [[String: Any]] = []
var focusedNodes: [String] = []
var matches: [AXUIElement] = []
let wanted = args.count == 4 ? args[3] : ""
var count = 0
func visit(_ element: AXUIElement, _ depth: Int) {
    guard depth <= 48 else { fail("Accessibility depth budget exceeded") }
    count += 1
    guard count <= 8192 else { fail("Accessibility node budget exceeded") }
    let identifier = text(element, kAXIdentifierAttribute)
    if !identifier.isEmpty {
        let names = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].map { text(element, $0) }.filter { !$0.isEmpty }
        let enabled = attribute(element, kAXEnabledAttribute) as? Bool
        let isFocused = attribute(element, kAXFocusedAttribute) as? Bool
        nodes.append(["id": identifier, "labels": names, "enabled": enabled ?? true,
                      "role": text(element, kAXRoleAttribute),
                      "focused": isFocused.map { $0 as Any } ?? NSNull()])
        if isFocused == true {
            var owner: pid_t = 0
            guard AXUIElementGetPid(element, &owner) == .success && owner == pid else {
                fail("Focused node is not owned by test process")
            }
            focusedNodes.append(identifier)
        }
        if identifier == wanted { matches.append(element) }
    }
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        visit(child, depth + 1)
    }
}
visit(windows[0], 0)
if args[1] == "invoke" {
    guard args.count == 4, matches.count == 1 else { fail("Expected exactly one identified action") }
    guard attribute(matches[0], kAXEnabledAttribute) as? Bool != false else { fail("Action disabled") }
    guard isFocused(windowState()) else { fail("Native test window lost foreground focus before AXPress") }
    let result = AXUIElementPerformAction(matches[0], kAXPressAction as CFString)
    guard result == .success else { fail("AXPress failed: \(result.rawValue)") }
    print("invoked")
} else {
    guard args.count == 3 else { fail("Unexpected argument") }
    let observations = [
        "application": focusObservation(app),
        "window": focusObservation(windows[0]),
        "system": focusObservation(AXUIElementCreateSystemWide()),
    ]
    let known = Set(nodes.compactMap { $0["id"] as? String })
    let reported = observations.values.compactMap { value -> String? in
        guard value["pid"] as? Int == Int(pid),
              let id = value["id"] as? String, known.contains(id) else { return nil }
        return id
    }
    let candidates = Set(reported + focusedNodes)
    // If routes disagree or no real focused identified control is exposed,
    // return no match. The driver still requires the precise expected ID.
    let state = windowState()
    let focusedId = isFocused(state) && candidates.count == 1 ? candidates.first! : ""
    let data = try JSONSerialization.data(withJSONObject: [
        "pid": Int(pid), "nodes": nodes, "window_state": state,
        "focused_id": focusedId,
        "focus_observation": [
            "routes": observations, "focused_nodes": focusedNodes,
            "candidates": candidates.sorted(),
        ],
    ], options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
}
