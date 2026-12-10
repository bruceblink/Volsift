// Actual NSOpenPanel interaction for the disposable default-app fixture.
// Uses the runner's existing Accessibility trust. No TCC changes, app-side
// selection hook, fake picker response, or interaction with another PID.
import AppKit
import ApplicationServices
import Darwin
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(2)
}
func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}
func string(_ element: AXUIElement, _ name: String) -> String {
    attribute(element, name) as? String ?? ""
}
func axElement(_ value: CFTypeRef?) -> AXUIElement? {
    guard let value = value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return unsafeBitCast(value, to: AXUIElement.self)
}
// Use the same POSIX canonicalization as Python Path.resolve. Foundation
// file URLs can standardize system aliases and directory trailing slashes
// differently. Do not weaken the containment check to accept that spelling.
func canonicalDirectory(_ path: String) -> String? {
    guard path.hasPrefix("/"), !path.utf8.contains(0) else { return nil }
    guard let resolved = path.withCString({ Darwin.realpath($0, nil) }) else { return nil }
    defer { Darwin.free(resolved) }
    let canonical = String(cString: resolved)
    var isDirectory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: canonical, isDirectory: &isDirectory),
          isDirectory.boolValue else { return nil }
    return canonical
}

func validateFixture(_ root: String, _ path: String) {
    guard let fixture = canonicalDirectory(root),
          let actual = canonicalDirectory(path)
    else { fail("Picker root or destination is not an existing directory") }
    guard fixture == root, actual == path else {
        fail("Noncanonical picker path; root_matches=\(fixture == root) destination_matches=\(actual == path)")
    }
    guard fixture != "/", actual.hasPrefix(fixture + "/") else {
        fail("Picker destination must be a strict descendant of the canonical test fixture")
    }
}

let args = CommandLine.arguments
// Exercise the exact production-test guard before requesting any AX action.
// This mode does not open a window or select anything.
if args.count == 4 && args[1] == "--validate-fixture-path" {
    validateFixture(args[2], args[3])
    print("validated")
    exit(0)
}
guard args.count == 5, let pid = Int32(args[1]), pid > 0,
      args[2].hasPrefix("/"), !args[3].isEmpty,
      args[4].hasPrefix("/")
else { fail("usage: native-cleanup-picker PID DIRECTORY PROMPT FIXTURE_ROOT") }
let path = args[2]
let prompt = args[3]
validateFixture(args[4], path)
guard AXIsProcessTrusted() else { fail("Existing Accessibility trust required") }
let app = AXUIElementCreateApplication(pid)

func foreground() -> Bool {
    NSWorkspace.shared.frontmostApplication?.processIdentifier == pid &&
        NSRunningApplication(processIdentifier: pid)?.isActive == true
}
func focusedWindow() -> AXUIElement? {
    guard foreground() else { return nil }
    return axElement(attribute(app, kAXFocusedWindowAttribute))
}
func walk(_ root: AXUIElement, _ predicate: (AXUIElement) -> Bool) -> [AXUIElement] {
    var result: [AXUIElement] = []
    var count = 0
    func visit(_ item: AXUIElement, _ depth: Int) {
        count += 1
        guard depth <= 48 && count <= 8192 else { fail("Picker tree budget exceeded") }
        if predicate(item) { result.append(item) }
        for child in attribute(item, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            visit(child, depth + 1)
        }
    }
    visit(root, 0)
    return result
}
func waitFor<T>(_ reason: String, _ predicate: () -> T?) -> T {
    let deadline = ProcessInfo.processInfo.systemUptime + 20
    repeat {
        if let result = predicate() { return result }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
    } while ProcessInfo.processInfo.systemUptime < deadline
    fail("Timed out: \(reason)")
}
func button(_ window: AXUIElement) -> AXUIElement? {
    let found = walk(window) {
        string($0, kAXRoleAttribute) == kAXButtonRole as String &&
            string($0, kAXTitleAttribute) == prompt
    }
    guard found.count <= 1 else { fail("Ambiguous picker action") }
    return found.first
}
func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    guard foreground() else { fail("Picker lost foreground focus") }
    guard let down = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false)
    else { fail("Unable to create targeted key event") }
    down.flags = flags
    up.flags = flags
    down.postToPid(pid)
    up.postToPid(pid)
}

// First prove the focused native panel contains the exact prompt supplied by
// the application. Never send the navigation shortcut to a normal window.
let panel = waitFor("focused native directory picker with prompt \(prompt)") {
    guard let window = focusedWindow(), button(window) != nil else { return nil as AXUIElement? }
    return window
}
guard string(panel, kAXRoleAttribute) == kAXWindowRole as String ||
        string(panel, kAXRoleAttribute) == kAXSheetRole as String
else { fail("Expected an actual native panel") }
key(5, [.maskCommand, .maskShift]) // Command-Shift-G: Go to Folder.
let field = waitFor("focused Go to Folder text field") {
    guard let window = focusedWindow(),
          let field = axElement(attribute(app, kAXFocusedUIElementAttribute))
    else { return nil as AXUIElement? }
    let role = string(field, kAXRoleAttribute)
    guard role == kAXTextFieldRole as String || role == kAXComboBoxRole as String else { return nil }
    let matches = walk(window) { CFEqual($0, field) }
    guard matches.count == 1 else { return nil }
    return field
}
guard AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, path as CFString) == .success
else { fail("Unable to enter the fixture path in native Go to Folder") }
guard string(field, kAXValueAttribute) == path else { fail("Native path entry mismatch") }
key(36) // Return: navigate to the specified directory.
let accept = waitFor("directory picker returned from Go to Folder") {
    guard let window = focusedWindow(), CFEqual(window, panel),
          let target = button(window),
          attribute(target, kAXEnabledAttribute) as? Bool != false
    else { return nil as AXUIElement? }
    // A still-active Go to Folder sheet must not be treated as acceptance.
    guard walk(window, { string($0, kAXRoleAttribute) == kAXSheetRole as String }).isEmpty
    else { return nil }
    return target
}
guard foreground(),
      AXUIElementPerformAction(accept, kAXPressAction as CFString) == .success
else { fail("Native picker acceptance failed") }
print("selected")
