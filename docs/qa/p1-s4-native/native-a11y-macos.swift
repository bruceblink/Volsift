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
      args[1] == "list" || args[1] == "invoke" || args[1] == "activate-window"
else { fail("usage: list PID | invoke PID ID | activate-window PID") }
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

func focusedIdentifier() -> String {
    guard let focused = attribute(app, kAXFocusedUIElementAttribute),
          CFGetTypeID(focused) == AXUIElementGetTypeID() else { return "" }
    return text(focused as! AXUIElement, kAXIdentifierAttribute)
}

var nodes: [[String: Any]] = []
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
        nodes.append(["id": identifier, "labels": names, "enabled": enabled ?? true, "role": text(element, kAXRoleAttribute)])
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
    let data = try JSONSerialization.data(withJSONObject: [
        "pid": Int(pid), "nodes": nodes, "window_state": windowState(),
        "focused_id": focusedIdentifier(),
    ], options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
}
