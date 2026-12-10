// Actual NSOpenPanel interaction for the disposable default-app fixture.
// Uses the runner's existing Accessibility trust. No TCC changes, app-side
// selection hook or fake picker response. Hosted CI uses native\n// session navigation; interactive machines retain PID-only event routing.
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
// NSOpenPanel can expose attached sheets outside AXChildren and can keep
// reporting the original panel as AXFocusedWindow during Go to Folder.
// Traverse only the launched application's panel, with bounded deduplication.
func contains(_ nodes: [AXUIElement], _ element: AXUIElement) -> Bool {
    nodes.contains { CFEqual($0, element) }
}
func walk(_ root: AXUIElement, _ predicate: (AXUIElement) -> Bool) -> [AXUIElement] {
    var seen: [AXUIElement] = []
    var result: [AXUIElement] = []
    func visit(_ item: AXUIElement, _ depth: Int) {
        if contains(seen, item) { return }
        guard depth <= 48 && seen.count < 8192 else { fail("Picker tree budget exceeded") }
        seen.append(item)
        if predicate(item) { result.append(item) }
        for name in [kAXChildrenAttribute as String, "AXSheets"] {
            for child in attribute(item, name) as? [AXUIElement] ?? [] {
                visit(child, depth + 1)
            }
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
    fail("Timed out: \(reason); \(lastObservation)")
}
var lastObservation = "no native picker observation"
func button(_ window: AXUIElement) -> AXUIElement? {
    let found = walk(window) {
        string($0, kAXRoleAttribute) == kAXButtonRole as String &&
            string($0, kAXTitleAttribute) == prompt
    }
    guard found.count <= 1 else { fail("Ambiguous picker action") }
    return found.first
}
func isTextInput(_ item: AXUIElement) -> Bool {
    let role = string(item, kAXRoleAttribute)
    guard string(item, kAXSubroleAttribute) != "AXSearchField" else { return false }
    guard [kAXTextFieldRole as String, kAXComboBoxRole as String,
           kAXTextAreaRole as String].contains(role) else { return false }
    var settable = DarwinBoolean(false)
    return AXUIElementIsAttributeSettable(item, kAXValueAttribute as CFString, &settable) == .success &&
        settable.boolValue
}
func isNavigationContainer(_ item: AXUIElement) -> Bool {
    let role = string(item, kAXRoleAttribute)
    return role == kAXSheetRole as String || role == "AXPopover" ||
        (role == kAXWindowRole as String &&
            string(item, kAXSubroleAttribute) == "AXDialog")
}
// A hosted macOS runner has a disposable GUI session. PID-posted events
// reached no Go to Folder UI on the previous run, despite AX trust and
// foreground focus. Use AppKit's normal session shortcut routing only on
// that hosted runner, never on a developer's interactive desktop.
let environment = ProcessInfo.processInfo.environment
let hostedSession = environment["GITHUB_ACTIONS"] == "true" &&
    environment["RUNNER_ENVIRONMENT"] == "github-hosted" &&
    environment["RUNNER_OS"] == "macOS"
let keyboardRoute = hostedSession ? "hosted-session" : "target-pid"

func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    guard foreground(), let before = focusedWindow() else {
        fail("Picker lost foreground focus")
    }
    // Only the navigation shortcut and navigation Return may be routed
    // this way. Paths themselves are still entered on a scoped AX element.
    guard (code == 5 && flags == [.maskCommand, .maskShift]) ||
          (code == 36 && flags.isEmpty) else { fail("Unexpected picker key") }
    guard CGPreflightPostEventAccess() else { fail("Existing keyboard event access required") }
    guard let source = CGEventSource(stateID: hostedSession ? .combinedSessionState : .privateState),
          let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
    else { fail("Unable to create picker navigation key event") }
    down.flags = flags
    up.flags = flags
    // The caller has verified the actual panel or its new focused input.
    // Recheck the foreground process and window immediately before posting.
    guard let current = focusedWindow(), CFEqual(current, before) else {
        fail("Picker changed focus before keyboard event")
    }
    if hostedSession {
        down.post(tap: .cgSessionEventTap)
        up.post(tap: .cgSessionEventTap)
    } else {
        down.postToPid(pid)
        up.postToPid(pid)
    }
    guard foreground() else { fail("Picker lost foreground focus after keyboard event") }
}

// First prove the focused native panel contains the exact prompt supplied by
// the application. Never send the navigation shortcut to a normal window.
let panel = waitFor("focused native directory picker with prompt \(prompt)") {
    guard let window = focusedWindow(), button(window) != nil,
          walk(window, {
              ["overview-choose-directory", "nav-overview", "nav-cleanup"].contains(
                  string($0, kAXIdentifierAttribute))
          }).isEmpty else { return nil as AXUIElement? }
    return window
}
guard string(panel, kAXRoleAttribute) == kAXWindowRole as String ||
        string(panel, kAXRoleAttribute) == kAXSheetRole as String
else { fail("Expected an actual native panel") }
let originalNodes = walk(panel) { _ in true }
func navigationNodes() -> [AXUIElement] {
    guard let window = focusedWindow() else {
        lastObservation = "target_foreground=\(foreground()); focused_window_unavailable"
        return []
    }
    var nodes = walk(panel) { _ in true }
    // A distinct focused native sheet/dialog may be reported as its own
    // AX window rather than as a child of the original panel.
    if !CFEqual(window, panel) {
        let appWindows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
        guard isNavigationContainer(window), !contains(originalNodes, window),
              contains(nodes, window) || (contains(appWindows, panel) && contains(appWindows, window))
        else {
            lastObservation = "focused window is not the verified picker or its navigation dialog"
            return []
        }
        for node in walk(window, { _ in true }) where !contains(nodes, node) {
            nodes.append(node)
        }
    }
    let added = nodes.filter { !contains(originalNodes, $0) }
    let focusedRole = axElement(attribute(app, kAXFocusedUIElementAttribute)).map {
        string($0, kAXRoleAttribute)
    } ?? "unavailable"
    // Only structural diagnostics, not values or titles from the file browser.
    let roles = Dictionary(grouping: added) { string($0, kAXRoleAttribute) }
        .map { "\($0.key)=\($0.value.count)" }.sorted().joined(separator: ",")
    lastObservation = "target_foreground=true; window_role=\(string(window, kAXRoleAttribute)); app_focus_role=\(focusedRole); new_roles=[\(roles)]; post_event_access=\(CGPreflightPostEventAccess()); keyboard_route=\(keyboardRoute)"
    return added
}
func reportedFocus(_ field: AXUIElement) -> Bool {
    if attribute(field, kAXFocusedAttribute) as? Bool == true { return true }
    var owners = [app, panel]
    if let window = focusedWindow() { owners.append(window) }
    return owners.contains { owner in
        guard let focused = axElement(attribute(owner, kAXFocusedUIElementAttribute)) else {
            return false
        }
        return CFEqual(focused, field)
    }
}

key(5, [.maskCommand, .maskShift]) // Command-Shift-G: Go to Folder.
let field = waitFor("new native Go to Folder path input") {
    let added = navigationNodes()
    let inputs = added.filter(isTextInput)
    let focused = inputs.filter(reportedFocus)
    guard focused.count <= 1 else { fail("Ambiguous focused picker path inputs") }
    if let field = focused.first { return field }
    // Some OS versions expose the focus only inside the attached sheet.
    // Do not touch an original search field or select among ambiguous inputs.
    let containers = added.filter(isNavigationContainer)
    let sheetInputs = inputs.filter { field in
        containers.contains { contains(walk($0, { _ in true }), field) }
    }
    guard sheetInputs.count == 1, let candidate = sheetInputs.first else {
        return nil as AXUIElement?
    }
    guard AXUIElementSetAttributeValue(candidate, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success,
          reportedFocus(candidate) else { return nil }
    return candidate
}
guard foreground(), reportedFocus(field), contains(navigationNodes(), field)
else { fail("Native Go to Folder input lost focus or picker scope") }
guard AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, path as CFString) == .success
else { fail("Unable to enter the fixture path in native Go to Folder") }
guard string(field, kAXValueAttribute) == path else { fail("Native path entry mismatch") }
guard foreground(), reportedFocus(field) else { fail("Native path field lost focus before navigation") }
key(36) // Return: navigate to the specified directory.
let accept = waitFor("directory picker returned from Go to Folder") {
    let added = navigationNodes()
    guard let window = focusedWindow(), CFEqual(window, panel),
          !contains(added, field), !added.contains(where: isNavigationContainer),
          let target = button(window),
          attribute(target, kAXEnabledAttribute) as? Bool != false
    else { return nil as AXUIElement? }
    return target
}
guard foreground(), let window = focusedWindow(), CFEqual(window, panel),
      AXUIElementPerformAction(accept, kAXPressAction as CFString) == .success
else { fail("Native picker acceptance failed") }
print("selected")
