import AppKit
import ApplicationServices
import Foundation
import ScreenCaptureKit

// The two completion handlers can run off the main thread. Protect the
// single result and keep the main run loop servicing native callbacks.
private final class WindowImageResult: @unchecked Sendable {
    private let lock = NSLock()
    private var result: Result<CGImage, Error>?

    func finish(_ value: Result<CGImage, Error>) {
        lock.lock()
        defer { lock.unlock() }
        if result == nil { result = value }
    }

    func read() -> Result<CGImage, Error>? {
        lock.lock()
        defer { lock.unlock() }
        return result
    }
}

private func captureError(_ message: String) -> NSError {
    NSError(domain: "VolsiftNativeCapture", code: 1,
            userInfo: [NSLocalizedDescriptionKey: message])
}

// Request a fresh compositor frame through the public single-window API.
// No display capture, app-side render substitution or permission prompt.
// SCShareableContent is used only to locate the already verified window ID
// and owner; no unrelated window metadata or pixels are retained.
@available(macOS 14.0, *)
private func freshWindowImage(windowID: CGWindowID, pid: pid_t, frame: CGRect) throws -> CGImage {
    let outcome = WindowImageResult()
    SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { content, error in
        if let error = error {
            outcome.finish(.failure(error))
            return
        }
        let matches = content?.windows.filter {
            $0.windowID == windowID && $0.owningApplication?.processID == pid && $0.isOnScreen
        } ?? []
        guard matches.count == 1, let owned = matches.first,
              abs(owned.frame.minX - frame.minX) <= 2,
              abs(owned.frame.minY - frame.minY) <= 2,
              abs(owned.frame.width - frame.width) <= 2,
              abs(owned.frame.height - frame.height) <= 2
        else {
            outcome.finish(.failure(captureError("ScreenCaptureKit window identity/geometry changed")))
            return
        }
        let filter = SCContentFilter(desktopIndependentWindow: owned)
        let scale = CGFloat(filter.pointPixelScale)
        guard scale.isFinite, scale > 0, scale <= 4,
              frame.width * scale <= 8192, frame.height * scale <= 8192
        else {
            outcome.finish(.failure(captureError("Invalid native window scale")))
            return
        }
        let configuration = SCStreamConfiguration()
        configuration.width = Int((frame.width * scale).rounded())
        configuration.height = Int((frame.height * scale).rounded())
        configuration.ignoreShadowsSingleWindow = true
        configuration.showsCursor = false
        configuration.capturesAudio = false
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration) { image, error in
            if let error = error {
                outcome.finish(.failure(error))
            } else if let image = image {
                outcome.finish(.success(image))
            } else {
                outcome.finish(.failure(captureError("ScreenCaptureKit returned no window image")))
            }
        }
    }
    let deadline = ProcessInfo.processInfo.systemUptime + 10.0
    while ProcessInfo.processInfo.systemUptime < deadline {
        if let result = outcome.read() { return try result.get() }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
    }
    throw captureError("Fresh owned-window capture timed out")
}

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
guard (args.count == 3 || args.count == 4 ||
       (args.count == 5 && ["capture", "wheel"].contains(args[1]))),
      let pid = Int32(args[2]), pid > 0,
      ["list", "reachability-list", "invoke", "seed-focus", "activate-window",
       "key", "wheel", "capture"].contains(args[1])
else { fail("usage: list/reachability-list PID | invoke/seed-focus PID ID | activate-window PID | key PID KEY | wheel PID VIEWPORT DIRECTION | capture PID PATH NAV_ID_OR_DASH") }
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
    let keys: [String: CGKeyCode] = ["down": 125, "up": 126, "enter": 36,
                                       "escape": 53, "backspace": 51, "tab": 48, "shift-tab": 48]
    guard args.count == 4, let code = keys[args[3]],
          isFocused(windowState()), CGPreflightPostEventAccess(),
          let source = CGEventSource(stateID: hosted ? .combinedSessionState : .privateState),
          let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true)
    else { fail("Native key input unavailable or target not foreground") }
    // A real press has separate down/up timestamps and a short dwell.
    // Previously both events were created at once and queued back-to-back;
    // the receipt proved only posting, not application delivery. Do not
    // synthesize repeats or retry an action that failed its state assertion.
    let keyFlags: CGEventFlags = args[3] == "shift-tab" ? .maskShift : []
    down.flags = keyFlags
    down.setIntegerValueField(.keyboardEventAutorepeat, value: 0)
    guard isFocused(windowState()) else { fail("Focus changed before key input") }
    if hosted {
        down.post(tap: .cgSessionEventTap)
    } else {
        down.postToPid(pid)
    }
    Thread.sleep(forTimeInterval: 0.09)
    guard let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
    else { fail("Unable to create native key release") }
    up.flags = keyFlags
    up.setIntegerValueField(.keyboardEventAutorepeat, value: 0)
    if hosted {
        up.post(tap: .cgSessionEventTap)
    } else {
        up.postToPid(pid)
    }
    Thread.sleep(forTimeInterval: 0.05)
    guard isFocused(windowState()) else { fail("Focus changed after key input") }
    print("keyed")
    exit(0)
}
if args[1] == "capture" {
    // Never request screen recording access or capture the whole desktop.
    // Only capture the unique, on-screen, layer-zero window owned by PID.
    let navIDs = ["nav-overview", "nav-scan", "nav-findings", "nav-cleanup", "nav-activity", "nav-settings"]
    guard hosted, args.count == 5, (navIDs.contains(args[4]) || args[4] == "-"),
          args[3].hasPrefix("/"),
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
    guard let bounds = owned[0][kCGWindowBounds as String] as? [String: NSNumber],
          let x = bounds["X"], let y = bounds["Y"],
          let w = bounds["Width"], let h = bounds["Height"],
          w.doubleValue > 0, h.doubleValue > 0
    else { fail("Missing captured window bounds") }
    let frame = CGRect(x: x.doubleValue, y: y.doubleValue,
                       width: w.doubleValue, height: h.doubleValue)
    // Retain the stricter ownership and foreground gate. This native capture
    // API differs from screencapture -l, which repeatedly returned cached
    // pixels after the native AX state had already advanced.
    guard #available(macOS 14.0, *) else {
        fail("Fresh native capture requires macOS 14 or later")
    }
    let image = try freshWindowImage(windowID: number.uint32Value, pid: pid, frame: frame)
    let bitmap = NSBitmapImageRep(cgImage: image)
    guard isFocused(windowState()),
          bitmap.pixelsWide >= 600, bitmap.pixelsHigh >= 400,
          let data = bitmap.representation(using: .png, properties: [:])
    else { fail("Native window capture failed") }
    try data.write(to: URL(fileURLWithPath: args[3]), options: .withoutOverwriting)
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

    // Verify the actual rendered page independently of the AX page state.
    // GPUI can publish the new AX tree before the compositor presents it.
    // Sample the right-hand interior of each native sidebar button at its
    // actual screen-space AX bounds, not a hard-coded window resolution.
    // Selected navigation uses the production #195AC3 fill. The modal
    // screenshot is separately checked for an actual AX sheet and unique
    // pixels; its background navigation may be hidden from AX or dimmed.
    var blueCounts: [String: Int] = [:]
    var visualNav: [String] = []
    if args[4] != "-" {
        let sx = CGFloat(bitmap.pixelsWide) / frame.width
        let sy = CGFloat(bitmap.pixelsHigh) / frame.height
        guard sx.isFinite, sy.isFinite, sx > 0, sy > 0,
              abs(sx - sy) < 0.05 * max(sx, sy)
        else { fail("Capture/window scale mismatch") }

        var nav: [String: AXUIElement] = [:]
        var count = 0
        func collectNav(_ element: AXUIElement, _ depth: Int) {
            count += 1
            guard count <= 8192, depth <= 48 else { fail("Navigation AX budget exceeded") }
            let id = text(element, kAXIdentifierAttribute)
            if navIDs.contains(id) {
                var owner: pid_t = 0
                guard nav[id] == nil,
                      AXUIElementGetPid(element, &owner) == .success, owner == pid
                else { fail("Ambiguous or foreign navigation control") }
                nav[id] = element
            }
            for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
                collectNav(child, depth + 1)
            }
        }
        collectNav(windows[0], 0)
        guard nav.count == navIDs.count else { fail("Missing native navigation controls") }

        for id in navIDs {
            guard let element = nav[id],
                  let position = attribute(element, kAXPositionAttribute),
                  let size = attribute(element, kAXSizeAttribute),
                  CFGetTypeID(position) == AXValueGetTypeID(),
                  CFGetTypeID(size) == AXValueGetTypeID()
            else { fail("Missing native navigation geometry for \(id)") }
            var origin = CGPoint.zero
            var extent = CGSize.zero
            guard AXValueGetValue(position as! AXValue, .cgPoint, &origin),
                  AXValueGetValue(size as! AXValue, .cgSize, &extent),
                  extent.width > 0, extent.height > 0
            else { fail("Invalid native navigation geometry for \(id)") }
            let rect = CGRect(origin: origin, size: extent)
            guard frame.insetBy(dx: -2, dy: -2).contains(rect)
            else { fail("Navigation geometry outside captured window: \(id)") }
            var blue = 0
            for fy in [CGFloat(0.25), 0.50, 0.75] {
                for fx in [CGFloat(0.60), 0.72, 0.84, 0.90] {
                    let px = Int(((rect.minX - frame.minX + rect.width * fx) * sx).rounded(.down))
                    let py = Int(((rect.minY - frame.minY + rect.height * fy) * sy).rounded(.down))
                    guard px >= 0, py >= 0, px < bitmap.pixelsWide, py < bitmap.pixelsHigh,
                          let c = bitmap.colorAt(x: px, y: py)?.usingColorSpace(.deviceRGB)
                    else { fail("Invalid navigation pixel sample") }
                    if c.blueComponent >= 0.45 &&
                        c.blueComponent - c.redComponent >= 0.20 &&
                        c.blueComponent - c.greenComponent >= 0.12 {
                        blue += 1
                    }
                }
            }
            blueCounts[id] = blue
            if blue >= 6 { visualNav.append(id) }
        }
    }
    let result = try JSONSerialization.data(withJSONObject: [
        "pid": Int(pid), "window_id": number, "width": bitmap.pixelsWide,
        "height": bitmap.pixelsHigh, "method": "macOS owned-window ScreenCaptureKit",
        "native_width": frame.width, "native_height": frame.height,
        "capture_scale_x": CGFloat(bitmap.pixelsWide) / frame.width,
        "capture_scale_y": CGFloat(bitmap.pixelsHigh) / frame.height,
        "window_state": windowState(), "sample_colors": colors.count,
        "visual_nav": visualNav, "nav_blue_counts": blueCounts,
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

// Native AX screen-space geometry; broad collection is opt-in for P7.
// AX coordinates are screen-space points, matching the scroll group.
func findingGeometry(_ element: AXUIElement) -> [CGFloat]? {
    guard let position = attribute(element, kAXPositionAttribute),
          let size = attribute(element, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(),
          CFGetTypeID(size) == AXValueGetTypeID()
    else { return nil }
    var origin = CGPoint.zero
    var extent = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &origin),
          AXValueGetValue(size as! AXValue, .cgSize, &extent),
          [origin.x, origin.y, extent.width, extent.height].allSatisfy({ $0.isFinite })
    else { return nil }
    return [origin.x, origin.y, extent.width, extent.height]
}

var nodes: [[String: Any]] = []
var focusedNodes: [String] = []
var matches: [AXUIElement] = []
var wheelAnchorElements: [String: [AXUIElement]] = [:]
let wheelAnchors = ["finding-detail-heading", "finding-detail-actions", "settings-text-scale-100", "scan-phase", "overview-scan-report"]
let wanted = args.count >= 4 && args[1] != "capture" ? args[3] : ""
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
        var node: [String: Any] = ["id": identifier, "labels": names, "enabled": enabled ?? true,
                                   "role": text(element, kAXRoleAttribute),
                                   "focused": isFocused.map { $0 as Any } ?? NSNull()]
        if args[1] == "reachability-list" || identifier == "findings-list" ||
            identifier.hasPrefix("finding-detail-") {
            if let rect = findingGeometry(element) {
                node["bounds"] = rect
            }
        }
        nodes.append(node)
        if isFocused == true {
            var owner: pid_t = 0
            guard AXUIElementGetPid(element, &owner) == .success && owner == pid else {
                fail("Focused node is not owned by test process")
            }
            focusedNodes.append(identifier)
        }
        if identifier == wanted { matches.append(element) }
        if args[1] == "wheel" && wheelAnchors.contains(identifier) {
            wheelAnchorElements[identifier, default: []].append(element)
        }
    }
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        visit(child, depth + 1)
    }
}
visit(windows[0], 0)
if args[1] == "seed-focus" {
    // Setup only. Never use AX focus to stand in for a Tab event.
    // The drawer seed is restricted to the active disposable hosted fixture
    // and the explicitly identified action area. It is not a keyboard result.
    let drawerSeed = hosted && wanted == "close-finding-detail" &&
        nodes.filter { ($0["id"] as? String) == "finding-detail-actions" }.count == 1 &&
        nodes.filter { ($0["id"] as? String) == "finding-detail-sheet" }.count == 1
    // The directory detail probe starts from the path-copy action. Keep this
    // seed scoped to the active overview detail group and its scroll viewport;
    // it is setup only and never represents a keyboard transition.
    let usageDetailSeed = hosted && wanted == "usage-copy-path" &&
        nodes.filter { ($0["id"] as? String) == "usage-detail" }.count == 1 &&
        nodes.filter { ($0["id"] as? String) == "overview-scroll-viewport" }.count == 1
    // The enabled-volume probe may seed only the cycle control in the
    // disposable synthetic A/B fixture, before any capacity action.
    // All subsequent Tab, Shift+Tab and Enter transitions use real keys.
    func uniqueVolumeNode(_ id: String, label: String? = nil, enabledButton: Bool = false) -> Bool {
        let found = nodes.filter { ($0["id"] as? String) == id }
        guard found.count == 1 else { return false }
        let item = found[0]
        if let label = label, (item["labels"] as? [String])?.contains(label) != true {
            return false
        }
        if enabledButton {
            return (item["role"] as? String) == "AXButton" && (item["enabled"] as? Bool) == true
        }
        return true
    }
    let volumeSeed = hosted && wanted == "overview-cycle-volume" &&
        uniqueVolumeNode("overview-scroll-viewport") &&
        uniqueVolumeNode("overview-volume-summary", label: "卷容量") &&
        uniqueVolumeNode("overview-volume-name", label: "验收卷 A") &&
        uniqueVolumeNode("overview-volume-snapshot", label: "合成容量快照 · 未刷新") &&
        uniqueVolumeNode("overview-cycle-volume", enabledButton: true) &&
        uniqueVolumeNode("overview-refresh-volumes", enabledButton: true)
    guard args.count == 4, (wanted == "nav-overview" || drawerSeed || usageDetailSeed || volumeSeed), matches.count == 1,
          attribute(matches[0], kAXEnabledAttribute) as? Bool != false,
          isFocused(windowState()) else { fail("Invalid native focus seed") }
    var owner: pid_t = 0
    guard AXUIElementGetPid(matches[0], &owner) == .success, owner == pid else {
        fail("Focus seed does not belong to fixture")
    }
    let result = AXUIElementSetAttributeValue(matches[0], kAXFocusedAttribute as CFString, kCFBooleanTrue)
    guard result == .success else { fail("AX focus seed failed: \(result.rawValue)") }
    print("seeded")
} else if args[1] == "wheel" {
    // Only disposable GitHub-hosted sessions, and only the actual owned
    // settings, scan, overview viewport or detail body. No caller-supplied screen coordinates.
    guard hosted, args.count == 5,
          ["settings-scroll-viewport", "finding-detail-sheet", "scan-scroll-viewport", "overview-scroll-viewport"].contains(wanted),
          ["up", "down"].contains(args[4]), matches.count == 1,
          isFocused(windowState()), CGPreflightPostEventAccess(),
          let windowRaw = findingGeometry(windows[0])
    else { fail("Native wheel input requires an owned hosted scroll target") }
    var owner: pid_t = 0
    guard AXUIElementGetPid(matches[0], &owner) == .success, owner == pid else {
        fail("Wheel viewport does not belong to fixture")
    }
    let frame = CGRect(x: windowRaw[0], y: windowRaw[1], width: windowRaw[2], height: windowRaw[3])
    func wheelGeometry() -> [CGFloat] {
        guard let body = findingGeometry(matches[0]) else { fail("Missing native scroll target") }
        if wanted != "finding-detail-sheet" { return body }
        // GPUI Kit Sheet owns the only scrolling body. Its title and footer
        // are fixed siblings. Use their actual AX geometry to determine an
        // interior wheel target; do not use the overflowing card midpoint.
        func anchor(_ id: String) -> CGRect {
            guard let elements = wheelAnchorElements[id], elements.count == 1,
                  let bounds = findingGeometry(elements[0]) else { fail("Missing unique detail anchor") }
            var anchorOwner: pid_t = 0
            guard AXUIElementGetPid(elements[0], &anchorOwner) == .success,
                  anchorOwner == pid else { fail("Wrong detail anchor owner") }
            let rect = CGRect(x: bounds[0], y: bounds[1], width: bounds[2], height: bounds[3])
            guard frame.contains(rect), rect.width > 0, rect.height > 0 else {
                fail("Invalid fixed detail anchor")
            }
            return rect
        }
        let heading = anchor("finding-detail-heading")
        let actions = anchor("finding-detail-actions")
        let band = CGRect(x: body[0], y: heading.maxY, width: body[2],
                          height: actions.minY - heading.maxY)
        guard band.height >= 160, band.width >= 80, frame.contains(band),
              actions.minX >= band.minX - 2, actions.maxX <= band.maxX + 2,
              heading.minX >= band.minX - 2, heading.maxX <= band.maxX + 2 else {
            fail("Invalid fixed detail scroll band")
        }
        return [band.minX, band.minY, band.width, band.height]
    }
    let raw = wheelGeometry()
    let rect = CGRect(x: raw[0], y: raw[1], width: raw[2], height: raw[3])
    // The settings/scan cards span the viewport, but their interior anchors
    // are inset. Derive a point in the measured left card padding, rather
    // than moving over text, buttons or scrollbar hit regions as content
    // shifts. The same owned AX anchor may be vertically offscreen.
    let settingsWheel = wanted == "settings-scroll-viewport"
    let scanWheel = wanted == "scan-scroll-viewport"
    let overviewWheel = wanted == "overview-scroll-viewport"
    let paddingWheel = settingsWheel || scanWheel || overviewWheel
    func paddingAnchor() -> [CGFloat] {
        guard let elements = wheelAnchorElements[settingsWheel ? "settings-text-scale-100" : (scanWheel ? "scan-phase" : "overview-scan-report")], elements.count == 1,
              (!settingsWheel || text(elements[0], kAXRoleAttribute) == "AXButton"),
              (!overviewWheel || text(elements[0], kAXRoleAttribute) == "AXGroup"),
              attribute(elements[0], kAXEnabledAttribute) as? Bool != false,
              let bounds = findingGeometry(elements[0]) else { fail("Missing measured wheel anchor") }
        var anchorOwner: pid_t = 0
        guard AXUIElementGetPid(elements[0], &anchorOwner) == .success, anchorOwner == pid,
              bounds[2] > 0, bounds[3] > 0,
              bounds[0] - rect.minX >= 10, bounds[0] + bounds[2] <= rect.maxX
        else { fail("Wheel anchor outside measured horizontal span") }
        return bounds
    }
    let anchor = paddingWheel ? paddingAnchor() : []
    let point = CGPoint(x: paddingWheel ? (rect.minX + anchor[0]) / 2 : rect.midX,
                        y: rect.midY)
    guard rect.width >= 80, rect.height >= 80, frame.contains(rect),
          CGDisplayBounds(CGMainDisplayID()).contains(point),
          let source = CGEventSource(stateID: .combinedSessionState),
          let move = CGEvent(mouseEventSource: source, mouseType: .mouseMoved,
                             mouseCursorPosition: point, mouseButton: .left),
          let event = CGEvent(scrollWheelEvent2Source: source, units: .pixel,
                              wheelCount: 1, wheel1: (args[4] == "down" ? -1 : 1) * Int32(min(280, max(48, rect.height * 0.6))),
                              wheel2: 0, wheel3: 0)
    else { fail("Invalid native wheel geometry or event") }
    guard isFocused(windowState()) else { fail("Focus changed before wheel input") }
    // Avoid injecting a second mouse move at the same point between
    // settings wheel events. Still verify the actual cursor before posting.
    let previousCursor = CGEvent(source: nil)?.location
    let cursorAtTarget = previousCursor.map {
        abs($0.x - point.x) <= 1 && abs($0.y - point.y) <= 1
    } ?? false
    if !paddingWheel || !cursorAtTarget {
        move.post(tap: .cgSessionEventTap)
        Thread.sleep(forTimeInterval: 0.06)
    }
    guard isFocused(windowState()), let cursor = CGEvent(source: nil)?.location,
          abs(cursor.x - point.x) <= 2, abs(cursor.y - point.y) <= 2,
          wheelGeometry() == raw, findingGeometry(windows[0]) == windowRaw,
          !paddingWheel || paddingAnchor() == anchor
    else { fail("Wheel target geometry or pointer changed") }
    event.location = point
    event.flags = []
    event.post(tap: .cgSessionEventTap)
    Thread.sleep(forTimeInterval: 0.08)
    guard isFocused(windowState()) else { fail("Focus changed after wheel input") }
    var receipt: [String: Any] = [
        "pid": Int(pid), "viewport": wanted, "direction": args[4],
        "bounds": raw, "window_bounds": windowRaw,
        "point": [cursor.x, cursor.y], "posted": true,
    ]
    if paddingWheel {
        receipt["anchor_bounds"] = anchor
        receipt["point_policy"] = settingsWheel ? "measured-settings-left-padding" : (scanWheel ? "measured-scan-left-padding" : "measured-overview-left-padding")
    }
    let data = try JSONSerialization.data(withJSONObject: receipt, options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
} else if args[1] == "invoke" {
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
    var response: [String: Any] = [
        "pid": Int(pid), "nodes": nodes, "window_state": state,
        "focused_id": focusedId,
        "focus_observation": [
            "routes": observations, "focused_nodes": focusedNodes,
            "candidates": candidates.sorted(),
        ],
    ]
    if args[1] == "reachability-list" {
        guard let bounds = findingGeometry(windows[0]) else { fail("Missing native window bounds") }
        response["window_bounds"] = bounds
        response["coordinate_space"] = "macOS AX screen points"
    }
    let data = try JSONSerialization.data(withJSONObject: response, options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
}
