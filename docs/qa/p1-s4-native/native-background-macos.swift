import AppKit
import ApplicationServices
import Foundation
import ScreenCaptureKit

// This helper only operates the uniquely identified disposable QA bundle.
// It never requests accessibility or screen-recording permission.
func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(2)
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func identifier(_ element: AXUIElement) -> String {
    attribute(element, kAXIdentifierAttribute) as? String ?? ""
}

func elementAttribute(_ element: AXUIElement, _ name: String) -> AXUIElement? {
    guard let value = attribute(element, name), CFGetTypeID(value) == AXUIElementGetTypeID() else {
        return nil
    }
    return (value as! AXUIElement)
}

func owned(_ element: AXUIElement, _ pid: pid_t) -> Bool {
    var owner: pid_t = 0
    return AXUIElementGetPid(element, &owner) == .success && owner == pid
}

func descendants(_ root: AXUIElement, _ pid: pid_t) -> [AXUIElement] {
    var result: [AXUIElement] = []
    func visit(_ element: AXUIElement, _ depth: Int) {
        guard depth <= 40, result.count < 8192 else { fail("Accessibility tree exceeds limit") }
        guard owned(element, pid) else { return }
        result.append(element)
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            visit(child, depth + 1)
        }
    }
    visit(root, 0)
    return result
}

func attributeNames(_ element: AXUIElement) -> [String] {
    var names: CFArray?
    guard AXUIElementCopyAttributeNames(element, &names) == .success else { return [] }
    return names as? [String] ?? []
}

// Report structure and the QA application's identifiers without reading
// content, paths, or titles from any other application.
func structure(_ root: AXUIElement, _ pid: pid_t) -> [String: Any] {
    var seen = 0
    var matches: [[String: Any]] = []
    func visit(_ element: AXUIElement, _ depth: Int) {
        guard depth <= 40, seen < 8192 else { return }
        seen += 1
        let id = identifier(element)
        if id.hasPrefix("volsift-") || ["nav-settings", "nav-findings"].contains(id) {
            matches.append(["id": id, "role": attribute(element, kAXRoleAttribute) as? String ?? "",
                            "owned": owned(element, pid)])
        }
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            visit(child, depth + 1)
        }
    }
    visit(root, 0)
    return ["role": attribute(root, kAXRoleAttribute) as? String ?? "",
            "subrole": attribute(root, kAXSubroleAttribute) as? String ?? "",
            "owned": owned(root, pid), "nodes": seen, "matches": matches]
}

// macOS may host status items in MenuBarAgent. Search only the system
// menu hosts and retain exact Volsift matches. Other item data is never output.
func hostStatusItems(_ pid: pid_t) -> [(AXUIElement, pid_t)] {
    let instances = NSWorkspace.shared.runningApplications.filter {
        $0.bundleIdentifier?.hasPrefix("io.github.bruceblink.volsift.qa.") == true
            || $0.bundleIdentifier == "io.github.bruceblink.volsift"
    }
    guard instances.count == 1, instances[0].processIdentifier == pid else { return [] }
    var matches: [(AXUIElement, pid_t)] = []
    for bundleID in ["com.apple.MenuBarAgent", "com.apple.controlcenter", "com.apple.systemuiserver"] {
        for host in NSRunningApplication.runningApplications(withBundleIdentifier: bundleID) {
            let hostPID = host.processIdentifier
            let hostApp = AXUIElementCreateApplication(hostPID)
            AXUIElementSetMessagingTimeout(hostApp, 2)
            var seen = 0
            func visit(_ element: AXUIElement, _ depth: Int) {
                guard depth <= 32, seen < 8192 else { return }
                seen += 1
                let role = attribute(element, kAXRoleAttribute) as? String ?? ""
                if ["AXMenuBarItem", "AXButton"].contains(role), owned(element, pid) {
                    let id = identifier(element)
                    let title = attribute(element, kAXTitleAttribute) as? String
                    let label = attribute(element, kAXDescriptionAttribute) as? String
                    if id == "volsift-status-item" || title == "Volsift" || label == "Volsift" {
                        if !matches.contains(where: { CFEqual($0.0, element) }) {
                            matches.append((element, hostPID))
                        }
                        return
                    }
                }
                for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
                    visit(child, depth + 1)
                }
            }
            for name in [kAXExtrasMenuBarAttribute, kAXMenuBarAttribute] {
                if let root = elementAttribute(hostApp, name) { visit(root, 0) }
            }
            for window in attribute(hostApp, kAXWindowsAttribute) as? [AXUIElement] ?? [] {
                visit(window, 0)
            }
        }
    }
    let exact = matches.filter { identifier($0.0) == "volsift-status-item" }
    return exact.isEmpty ? matches : exact
}

// Match the native status button's logged window to the live compositor and
// accessibility trees before operating it. Never click a guessed position.
func statusButton(_ pid: pid_t) -> AXUIElement? {
    let env = ProcessInfo.processInfo.environment
    guard let number = env["VOLSIFT_QA_STATUS_WINDOW"].flatMap(UInt32.init), number > 0,
          let raw = env["VOLSIFT_QA_STATUS_RECT"],
          let rect = try? JSONDecoder().decode([Double].self, from: Data(raw.utf8)), rect.count == 4,
          rect.allSatisfy(\.isFinite), rect[2] > 0, rect[2] <= 100, rect[3] > 0, rect[3] <= 100,
          let screen = NSScreen.screens.first else { return nil }
    let frame = CGRect(x: rect[0], y: screen.frame.maxY - rect[1] - rect[3],
                       width: rect[2], height: rect[3])
    guard let windows = CGWindowListCopyWindowInfo([.optionIncludingWindow, .optionOnScreenOnly],
                                                    number) as? [[String: Any]],
          let window = windows.first(where: { ($0[kCGWindowNumber as String] as? NSNumber)?.uint32Value == number }),
          (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid,
          let bounds = window[kCGWindowBounds as String] as? [String: NSNumber],
          let x = bounds["X"], let y = bounds["Y"], let w = bounds["Width"], let h = bounds["Height"]
    else { return nil }
    let windowFrame = CGRect(x: x.doubleValue, y: y.doubleValue, width: w.doubleValue, height: h.doubleValue)
    guard windowFrame.insetBy(dx: -2, dy: -2).contains(frame) else { return nil }
    var hit: AXUIElement?
    let result = AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(frame.midX), Float(frame.midY), &hit)
    guard result == .success, let hit, owned(hit, pid), identifier(hit) == "volsift-status-item" else { return nil }
    return hit
}

func unique(_ elements: [AXUIElement], _ id: String) -> AXUIElement? {
    let matches = elements.filter { identifier($0) == id }
    guard matches.count <= 1 else { fail("Ambiguous accessibility identifier: \(id)") }
    return matches.first
}

func press(_ element: AXUIElement, _ pid: pid_t) {
    guard owned(element, pid),
          (attribute(element, kAXEnabledAttribute) as? Bool) != false,
          AXUIElementPerformAction(element, kAXPressAction as CFString) == .success
    else { fail("Owned accessibility action failed") }
}

private final class CaptureResult: @unchecked Sendable {
    private let lock = NSLock()
    private var result: Result<CGImage, Error>?

    func finish(_ value: Result<CGImage, Error>) {
        lock.lock()
        defer { lock.unlock() }
        result = value
    }

    func read() -> Result<CGImage, Error>? {
        lock.lock()
        defer { lock.unlock() }
        return result
    }
}

// Capture only the test application's single on-screen window. No display
// capture or permission requests are made.
@available(macOS 14.0, *)
func captureWindow(_ pid: pid_t, destination: URL) -> [String: Any] {
    _ = NSApplication.shared
    _ = NSWorkspace.shared
    guard CGPreflightScreenCaptureAccess() else { fail("Existing screen recording permission unavailable") }
    guard !FileManager.default.fileExists(atPath: destination.path) else { fail("Capture already exists") }
    let outcome = CaptureResult()
    SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { content, error in
        if let error { outcome.finish(.failure(error)); return }
        let windows = content?.windows.filter {
            $0.owningApplication?.processID == pid && $0.isOnScreen &&
                $0.frame.width >= 600 && $0.frame.height >= 400
        } ?? []
        guard windows.count == 1, let window = windows.first else {
            outcome.finish(.failure(NSError(domain: "VolsiftQA", code: 1))); return
        }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let scale = CGFloat(filter.pointPixelScale)
        guard scale > 0, scale <= 4, window.frame.width * scale <= 8192,
              window.frame.height * scale <= 8192 else {
            outcome.finish(.failure(NSError(domain: "VolsiftQA", code: 2))); return
        }
        let config = SCStreamConfiguration()
        config.width = Int((window.frame.width * scale).rounded())
        config.height = Int((window.frame.height * scale).rounded())
        config.ignoreShadowsSingleWindow = true
        config.showsCursor = false
        config.capturesAudio = false
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) { image, error in
            if let error { outcome.finish(.failure(error)) }
            else if let image { outcome.finish(.success(image)) }
            else { outcome.finish(.failure(NSError(domain: "VolsiftQA", code: 3))) }
        }
    }
    let deadline = ProcessInfo.processInfo.systemUptime + 12
    while ProcessInfo.processInfo.systemUptime < deadline {
        if let result = outcome.read() {
            guard let image = try? result.get() else { fail("Owned window capture failed") }
            let bitmap = NSBitmapImageRep(cgImage: image)
            guard let data = bitmap.representation(using: .png, properties: [:]),
                  (try? data.write(to: destination, options: .withoutOverwriting)) != nil else {
                fail("Owned window PNG could not be saved")
            }
            return ["width": image.width, "height": image.height, "pid": Int(pid)]
        }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
    }
    fail("Owned window capture timed out")
}

let args = CommandLine.arguments
if args.count == 2 && args[1] == "trust-check" {
    guard AXIsProcessTrusted() else { fail("Existing accessibility permission unavailable") }
    print("trusted")
    exit(0)
}
guard (args.count == 3 && args[1] == "find") || (args.count >= 4 && args.count <= 5 && args[1] != "find")
else { fail("usage: find BUNDLE | inspect/close/menu/window PID BUNDLE [ID]") }
guard AXIsProcessTrusted() else { fail("Existing accessibility permission unavailable") }

let bundlePath = URL(fileURLWithPath: args[args[1] == "find" ? 2 : 3])
    .standardizedFileURL.resolvingSymlinksInPath()
guard bundlePath.path.contains("/volsift-background-qa-"), bundlePath.pathExtension == "app",
      let bundle = Bundle(url: bundlePath), let bundleID = bundle.bundleIdentifier,
      bundleID.hasPrefix("io.github.bruceblink.volsift.qa."),
      let executable = bundle.executableURL?.standardizedFileURL.resolvingSymlinksInPath()
else { fail("Expected a uniquely identified disposable QA bundle") }

func matches(_ app: NSRunningApplication) -> Bool {
    app.bundleIdentifier == bundleID &&
        app.bundleURL?.standardizedFileURL.resolvingSymlinksInPath() == bundlePath &&
        app.executableURL?.standardizedFileURL.resolvingSymlinksInPath() == executable
}

if args[1] == "find" {
    guard args.count == 3 else { fail("Unexpected arguments") }
    let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter(matches)
    guard apps.count <= 1 else { fail("Multiple QA processes") }
    print(apps.first.map { String($0.processIdentifier) } ?? "")
    exit(0)
}

guard args.count == 4 || args.count == 5, let pid = Int32(args[2]), pid > 0,
      let running = NSRunningApplication(processIdentifier: pid), matches(running)
else { fail("Process is not the specified QA bundle") }
let app = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(app, 2)
let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []

// A status item may add a native accessibility window. Identify the product
// document by its actual navigation controls before counting or closing it.
let documentWindows = windows.filter { window in
    let elements = descendants(window, pid)
    return unique(elements, "nav-settings") != nil && unique(elements, "nav-findings") != nil
}

func menuElements() -> [AXUIElement] {
    if let extras = elementAttribute(app, kAXExtrasMenuBarAttribute) {
        return descendants(extras, pid)
    }
    let hosts = hostStatusItems(pid)
    let status = statusButton(pid) ?? (hosts.count == 1 ? hosts[0].0 : nil)
    guard let status else { return [] }
    return descendants(status, pid)
}

let statusID = "volsift-status-item"
let menuIDs: Set<String> = [
    "volsift-show-window", "volsift-toggle-background", "volsift-show-results", "volsift-quit",
]
let windowIDs: Set<String> = [
    "nav-settings", "nav-findings", "settings-background-enable", "settings-background-disable",
    "settings-login-enable", "settings-login-disable",
]
let observedWindowIDs = windowIDs.union(["settings-background-status", "settings-login-status", "findings-list"])

func menuIdentifier(_ element: AXUIElement) -> String? {
    guard attribute(element, kAXRoleAttribute) as? String == "AXMenuItem" else { return nil }
    let id = identifier(element)
    if menuIDs.contains(id) || id == "volsift-background-status" { return id }
    let title = attribute(element, kAXTitleAttribute) as? String ?? ""
    switch title {
    case "显示 Volsift": return "volsift-show-window"
    case "暂停后台扫描", "恢复后台扫描": return "volsift-toggle-background"
    case "查看扫描结果": return "volsift-show-results"
    case "退出 Volsift": return "volsift-quit"
    default: return title.hasPrefix("后台扫描：") ? "volsift-background-status" : nil
    }
}

func openMenuItems(_ pid: pid_t, _ app: AXUIElement, _ status: AXUIElement) -> [(String, AXUIElement)] {
    var found: [(String, AXUIElement)] = []
    var seen = 0
    func visit(_ element: AXUIElement, _ depth: Int) {
        guard depth <= 36, seen < 8192 else { return }
        seen += 1
        if owned(element, pid), let id = menuIdentifier(element) {
            if !found.contains(where: { CFEqual($0.1, element) }) { found.append((id, element)) }
            return
        }
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            visit(child, depth + 1)
        }
    }
    visit(status, 0)
    if let shown = elementAttribute(status, "AXShownMenuUIElement") { visit(shown, 0) }
    for root in attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? [] { visit(root, 0) }
    for name in [kAXFocusedUIElementAttribute, "AXShownMenuUIElement", kAXExtrasMenuBarAttribute] {
        if let root = elementAttribute(app, name) { visit(root, 0) }
    }
    for host in NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.MenuBarAgent") {
        let hostApp = AXUIElementCreateApplication(host.processIdentifier)
        for root in attribute(hostApp, kAXWindowsAttribute) as? [AXUIElement] ?? [] { visit(root, 0) }
        if let root = elementAttribute(hostApp, kAXFocusedUIElementAttribute) { visit(root, 0) }
    }
    return found
}

// The hosted status item can reject AXPress while remaining visible. Use a
// single mouse click only after a fresh system hit-test identifies this exact
// application's status button at its real AX frame.
func clickVerifiedStatus(_ status: AXUIElement, _ pid: pid_t) -> Bool {
    guard owned(status, pid), identifier(status) == "volsift-status-item",
          let position = attribute(status, kAXPositionAttribute), let size = attribute(status, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID(),
          CGPreflightPostEventAccess() else { return false }
    var origin = CGPoint.zero
    var extent = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &origin),
          AXValueGetValue(size as! AXValue, .cgSize, &extent),
          extent.width > 0, extent.width <= 100, extent.height > 0, extent.height <= 40,
          origin.y >= 0, origin.y + extent.height <= 60 else { return false }
    let point = CGPoint(x: origin.x + extent.width / 2, y: origin.y + extent.height / 2)
    var hit: AXUIElement?
    guard AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &hit) == .success,
          let hit, isStatusProxy(hit, status, pid),
          let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left),
          let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left)
    else { return false }
    down.post(tap: .cgSessionEventTap)
    Thread.sleep(forTimeInterval: 0.08)
    up.post(tap: .cgSessionEventTap)
    return true
}

// On macOS 27 the hit-tested button may be the MenuBarAgent proxy of
// the application's AXButton. Require both the owned button geometry and an
// exact Volsift label on the system-owned proxy.
func isStatusProxy(_ hit: AXUIElement, _ status: AXUIElement, _ pid: pid_t) -> Bool {
    if owned(hit, pid) && identifier(hit) == "volsift-status-item" { return true }
    var host: pid_t = 0
    guard AXUIElementGetPid(hit, &host) == .success,
          NSRunningApplication(processIdentifier: host)?.bundleIdentifier == "com.apple.MenuBarAgent",
          attribute(hit, kAXRoleAttribute) as? String == "AXButton" else { return false }
    func firstGroup(_ start: AXUIElement) -> AXUIElement? {
        var current: AXUIElement? = start
        for _ in 0..<8 {
            guard let element = current else { break }
            let role = attribute(element, kAXRoleAttribute) as? String ?? ""
            if role == "AXGroup" { return element }
            current = elementAttribute(element, kAXParentAttribute)
        }
        return nil
    }
    func frame(_ element: AXUIElement) -> CGRect? {
        var origin = CGPoint.zero
        var size = CGSize.zero
        guard let p = attribute(element, kAXPositionAttribute), let s = attribute(element, kAXSizeAttribute),
              CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID(),
              AXValueGetValue(p as! AXValue, .cgPoint, &origin), AXValueGetValue(s as! AXValue, .cgSize, &size)
        else { return nil }
        return CGRect(origin: origin, size: size)
    }
    guard let group = firstGroup(status), let hitGroup = firstGroup(hit), CFEqual(group, hitGroup),
          let groupFrame = frame(group), let statusFrame = frame(status), let hitFrame = frame(hit),
          groupFrame.width > 0, groupFrame.width <= 100, groupFrame.height > 0, groupFrame.height <= 40,
          groupFrame.insetBy(dx: -2, dy: -2).contains(statusFrame),
          statusFrame.insetBy(dx: -2, dy: -2).contains(hitFrame) else { return false }
    var buttons: [AXUIElement] = []
    var seen = 0
    func visit(_ element: AXUIElement, _ depth: Int) {
        guard depth < 8, seen < 80 else { return }
        seen += 1
        if attribute(element, kAXRoleAttribute) as? String == "AXButton" && owned(element, pid) {
            buttons.append(element)
            return
        }
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] { visit(child, depth + 1) }
    }
    visit(group, 0)
    return buttons.count == 1 && CFEqual(buttons[0], status)
}

func statusGeometry(_ status: AXUIElement, _ pid: pid_t) -> [String: Any] {
    var origin = CGPoint.zero
    var extent = CGSize.zero
    guard let position = attribute(status, kAXPositionAttribute), let size = attribute(status, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID(),
          AXValueGetValue(position as! AXValue, .cgPoint, &origin),
          AXValueGetValue(size as! AXValue, .cgSize, &extent) else { return ["geometry_available": false] }
    let point = CGPoint(x: origin.x + extent.width / 2, y: origin.y + extent.height / 2)
    var hit: AXUIElement?
    let error = AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &hit)
    var hitContainsStatus = false
    var hitRole = ""
    if let hit {
        hitRole = attribute(hit, kAXRoleAttribute) as? String ?? ""
        hitContainsStatus = containsStatus(hit, status, pid)
    }
    return ["geometry_available": true, "bounds": [origin.x, origin.y, extent.width, extent.height],
            "hit_error": error.rawValue, "hit_owned": hit.map { owned($0, pid) } ?? false,
            "hit_matches_id": hit.map { identifier($0) == "volsift-status-item" } ?? false,
            "hit_equal": hit.map { CFEqual($0, status) } ?? false,
            "hit_role": hitRole, "hit_contains_status": hitContainsStatus,
            "hit_verified_proxy": hit.map { isStatusProxy($0, status, pid) } ?? false,
            "post_allowed": CGPreflightPostEventAccess()]
}

func containsStatus(_ root: AXUIElement, _ status: AXUIElement, _ pid: pid_t) -> Bool {
    var count = 0
    func visit(_ element: AXUIElement, _ depth: Int) -> Bool {
        guard depth < 8, count < 80 else { return false }
        count += 1
        if CFEqual(element, status) && owned(element, pid) && identifier(element) == "volsift-status-item" { return true }
        return (attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []).contains { visit($0, depth + 1) }
    }
    let role = attribute(root, kAXRoleAttribute) as? String ?? ""
    guard ["AXMenuBarItem", "AXButton", "AXGroup", "AXHostingView"].contains(role) else { return false }
    return visit(root, 0)
}

func dockItem(for bundle: URL) -> (AXUIElement, pid_t)? {
    let docks = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock")
    guard docks.count == 1 else { return nil }
    let dockPID = docks[0].processIdentifier
    let root = AXUIElementCreateApplication(dockPID)
    var matches: [AXUIElement] = []
    var count = 0
    func visit(_ element: AXUIElement, _ depth: Int) {
        guard depth < 12, count < 2048 else { return }
        count += 1
        if attribute(element, kAXSubroleAttribute) as? String == "AXApplicationDockItem" {
            let value = attribute(element, kAXURLAttribute)
            let url = (value as? URL) ?? (value as? String).flatMap(URL.init(string:))
            if url?.standardizedFileURL.resolvingSymlinksInPath() == bundle { matches.append(element) }
            return
        }
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] { visit(child, depth + 1) }
    }
    visit(root, 0)
    return matches.count == 1 ? (matches[0], dockPID) : nil
}

switch args[1] {
case "quit-app":
    guard args.count == 4, running.terminate() else { fail("Owned QA application did not accept quit") }
    print("requested")
case "dock-reopen":
    guard args.count == 4, let (item, dockPID) = dockItem(for: bundlePath), owned(item, dockPID)
    else { fail("Unique Dock item for this QA bundle unavailable") }
    AXUIElementSetMessagingTimeout(item, 2)
    let result = AXUIElementPerformAction(item, kAXPressAction as CFString)
    guard result == .success || result == .cannotComplete else { fail("Owned Dock item press failed") }
    print("requested")
case "diagnose":
    guard args.count == 4 else { fail("Unexpected arguments") }
    let extras = elementAttribute(app, kAXExtrasMenuBarAttribute)
    let menu = elementAttribute(app, kAXMenuBarAttribute)
    let info: [String: Any] = ["pid": Int(pid), "app_attributes": attributeNames(app),
                               "windows": windows.map { structure($0, pid) },
                               "host_status_matches": hostStatusItems(pid).map { element, host in
                                   ["host_pid": Int(host), "owner_pid": Int(pid), "id": identifier(element),
                                    "role": attribute(element, kAXRoleAttribute) as? String ?? "",
                                    "geometry": statusGeometry(element, pid)] as [String: Any]
                               },
                               "extras": extras.map { structure($0, pid) } as Any? ?? NSNull(),
                               "menu": menu.map { structure($0, pid) } as Any? ?? NSNull()]
    let data = try JSONSerialization.data(withJSONObject: info, options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
case "inspect":
    guard args.count == 4 else { fail("Unexpected arguments") }
    let elements = menuElements()
    let status = unique(elements, statusID)
    let windowElements = documentWindows.flatMap { descendants($0, pid) }
    let windowControls = windowElements.filter { observedWindowIDs.contains(identifier($0)) }.map { element in
        ["id": identifier(element), "enabled": (attribute(element, kAXEnabledAttribute) as? Bool) ?? true,
         "labels": [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute]
            .compactMap { attribute(element, $0) as? String }] as [String: Any]
    }
    let info: [String: Any] = [
        "pid": Int(pid), "bundle_id": bundleID, "active": running.isActive,
        "hidden": running.isHidden, "window_count": documentWindows.count,
        "status_present": status != nil,
        "status_role": status.flatMap { attribute($0, kAXRoleAttribute) as? String } ?? "",
        "menu_ids": elements.map(identifier).filter { menuIDs.contains($0) || $0 == "volsift-background-status" },
        "window_controls": windowControls,
    ]
    let data = try JSONSerialization.data(withJSONObject: info, options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
case "close":
    guard args.count == 4, documentWindows.count == 1, owned(documentWindows[0], pid),
          let close = elementAttribute(documentWindows[0], kAXCloseButtonAttribute)
    else { fail("Expected exactly one owned window with a close button") }
    press(close, pid)
    print("closed")
case "menu":
    guard args.count == 5, menuIDs.contains(args[4]), let status = unique(menuElements(), statusID)
    else { fail("Missing owned status item or unsupported menu action") }
    AXUIElementSetMessagingTimeout(status, 1.5)
    let opened = AXUIElementPerformAction(status, kAXPressAction as CFString)
    // AppKit can keep the press call open while a menu tracks. The menu's
    // actual controls below establish whether the action opened it.
    guard opened == .success || opened == .cannotComplete else { fail("Status button press failed") }
    let deadline = ProcessInfo.processInfo.systemUptime + 3
    var items: [(String, AXUIElement)] = []
    while ProcessInfo.processInfo.systemUptime < deadline {
        items = openMenuItems(pid, app, status)
        if Set(items.map { $0.0 }) == menuIDs.union(["volsift-background-status"]) { break }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
    }
    var clicked = false
    if Set(items.map { $0.0 }) != menuIDs.union(["volsift-background-status"]) {
        clicked = clickVerifiedStatus(status, pid)
        if clicked {
            let retryDeadline = ProcessInfo.processInfo.systemUptime + 5
            while ProcessInfo.processInfo.systemUptime < retryDeadline {
                items = openMenuItems(pid, app, status)
                if Set(items.map { $0.0 }) == menuIDs.union(["volsift-background-status"]) { break }
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
            }
        }
    }
    let expected = menuIDs.union(["volsift-background-status"])
    guard Set(items.map { $0.0 }) == expected, items.count == expected.count,
          let target = items.first(where: { $0.0 == args[4] })?.1
    else { fail("Owned menu unavailable: opened=\(opened.rawValue), verified_click=\(clicked), recognized=\(items.map { $0.0 })") }
    let menuState = items.map { id, element -> [String: Any] in
        return ["id": id, "title": (attribute(element, kAXTitleAttribute) as? String) ?? "",
                "enabled": (attribute(element, kAXEnabledAttribute) as? Bool) ?? false]
    }
    guard owned(target, pid), (attribute(target, kAXEnabledAttribute) as? Bool) == true else {
        fail("Owned menu action is disabled")
    }
    AXUIElementSetMessagingTimeout(target, 1.5)
    let selected = AXUIElementPerformAction(target, kAXPressAction as CFString)
    guard selected == .success || selected == .cannotComplete else { fail("Owned menu action failed") }
    let data = try JSONSerialization.data(withJSONObject: ["selected": args[4], "items": menuState], options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
case "window":
    guard args.count == 5, windowIDs.contains(args[4]), documentWindows.count == 1,
          let target = unique(descendants(documentWindows[0], pid), args[4])
    else { fail("Missing owned window control or unsupported action") }
    press(target, pid)
    print("invoked")
case "capture":
    guard args.count == 4, running.isActive, #available(macOS 14.0, *) else {
        fail("Capture requires the active QA application on macOS 14 or newer")
    }
    let destination = bundlePath.deletingLastPathComponent().appendingPathComponent("window.png")
    let data = try JSONSerialization.data(withJSONObject: captureWindow(pid, destination: destination))
    print(String(decoding: data, as: UTF8.self))
default:
    fail("Unsupported action")
}
