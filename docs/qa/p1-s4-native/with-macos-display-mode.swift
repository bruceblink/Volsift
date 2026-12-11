// Only for the disposable GitHub-hosted native acceptance job.
// CGDisplaySetDisplayMode is temporary for the lifetime of this process.
// Keep the owner process alive during the Python matrix; explicitly restore
// the original mode and verify it even after a failed matrix.
import AppKit
import CoreGraphics
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(2)
}
let env = ProcessInfo.processInfo.environment
guard env["GITHUB_ACTIONS"] == "true",
      env["RUNNER_ENVIRONMENT"] == "github-hosted",
      env["RUNNER_OS"] == "macOS"
else { fail("Display preparation requires a disposable hosted macOS runner") }
let args = CommandLine.arguments
guard args.count == 7, args[1].hasPrefix("/"), args[2].hasPrefix("/"),
      !FileManager.default.fileExists(atPath: args[1])
else { fail("usage: display-wrapper RECEIPT PYTHON DRIVER BINARY HELPER OUTPUT") }

func modeData(_ mode: CGDisplayMode) -> [String: Any] {
    ["id": Int(mode.ioDisplayModeID), "width": mode.width, "height": mode.height,
     "pixel_width": mode.pixelWidth, "pixel_height": mode.pixelHeight,
     "refresh_rate": mode.refreshRate]
}
func sameMode(_ lhs: CGDisplayMode, _ rhs: CGDisplayMode) -> Bool {
    lhs.ioDisplayModeID == rhs.ioDisplayModeID &&
    lhs.width == rhs.width && lhs.height == rhs.height &&
    lhs.pixelWidth == rhs.pixelWidth && lhs.pixelHeight == rhs.pixelHeight &&
    lhs.refreshRate == rhs.refreshRate
}
let display = CGMainDisplayID()
func screenState() -> [String: Any] {
    let bounds = CGDisplayBounds(display)
    let visible = NSScreen.screens.count == 1 ? NSScreen.screens[0].visibleFrame : .zero
    return ["width": bounds.width, "height": bounds.height,
            "visible_width": visible.width, "visible_height": visible.height]
}
func sufficient() -> Bool {
    let state = screenState()
    return (state["visible_width"] as? CGFloat ?? 0) >= 1360 &&
           (state["visible_height"] as? CGFloat ?? 0) >= 900
}
func settle(_ predicate: () -> Bool) -> Bool {
    let deadline = ProcessInfo.processInfo.systemUptime + 4
    repeat {
        if predicate() { return true }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
    } while ProcessInfo.processInfo.systemUptime < deadline
    return predicate()
}

var receipt: [String: Any] = [
    "platform": "Darwin", "status": "failed",
    "scope": "temporary display mode of disposable hosted runner; no permission changes",
    "before_geometry": screenState(), "attempts": [[String: Any]](),
]
func save() {
    do {
        let data = try JSONSerialization.data(withJSONObject: receipt, options: [.prettyPrinted, .sortedKeys])
        try data.write(to: URL(fileURLWithPath: args[1]), options: .atomic)
    } catch { fail("Unable to save display receipt: \(error)") }
}
save()
var count: UInt32 = 0
guard CGGetOnlineDisplayList(0, nil, &count) == .success, count == 1,
      NSScreen.screens.count == 1, CGDisplayIsInMirrorSet(display) == 0,
      let original = CGDisplayCopyDisplayMode(display)
else { fail("Expected one non-mirrored native display and its original mode") }
receipt["original_mode"] = modeData(original)
save()

var ready = sufficient()
var attempts: [[String: Any]] = []
if !ready {
    // Only enumerate already advertised, desktop-usable modes. Logical
    // point dimensions, not Retina pixel dimensions, determine suitability.
    let modes = (CGDisplayCopyAllDisplayModes(display, nil) as? [CGDisplayMode] ?? [])
        .filter { $0.isUsableForDesktopGUI() }
    receipt["available_modes"] = modes.map(modeData)
    let candidates = modes.filter {
        $0.width >= 1400 && $0.height >= 950 && $0.width <= 3840 && $0.height <= 2160 &&
        !sameMode($0, original)
    }.sorted {
        if $0.width * $0.height != $1.width * $1.height {
            return $0.width * $0.height < $1.width * $1.height
        }
        return $0.ioDisplayModeID < $1.ioDisplayModeID
    }
    for mode in candidates.prefix(3) {
        let result = CGDisplaySetDisplayMode(display, mode, nil)
        ready = result == .success && settle {
            guard let actual = CGDisplayCopyDisplayMode(display) else { return false }
            return sameMode(actual, mode) && sufficient()
        }
        attempts.append(["requested_mode": modeData(mode), "result": Int(result.rawValue),
                         "actual_geometry": screenState(), "ready": ready])
        receipt["attempts"] = attempts
        save()
        if ready { break }
    }
}
receipt["ready"] = ready
receipt["prepared_geometry"] = screenState()
if let mode = CGDisplayCopyDisplayMode(display) { receipt["prepared_mode"] = modeData(mode) }
save()

// Even if a larger mode is unavailable, preserve actual smaller-size test
// evidence; the matrix must still reject clamped sizes.
let child = Process()
child.executableURL = URL(fileURLWithPath: args[2])
child.arguments = [args[3], "--binary", args[4], "--helper", args[5],
                   "--output", args[6], "--window-matrix"]
var childStatus: Int32 = 2
do {
    try child.run()
    child.waitUntilExit()
    childStatus = child.terminationStatus
} catch {
    receipt["child_error"] = String(describing: error)
}
receipt["matrix_exit_code"] = Int(childStatus)

// CGDisplaySetDisplayMode also reverts when its calling process exits.
// Check restoration before reporting success; do not change permanent settings.
var restoreCode = CGError.success
if CGDisplayCopyDisplayMode(display).map({ sameMode($0, original) }) != true {
    restoreCode = CGDisplaySetDisplayMode(display, original, nil)
}
let restored = restoreCode == .success && settle {
    CGDisplayCopyDisplayMode(display).map({ sameMode($0, original) }) == true
}
receipt["restore_result"] = Int(restoreCode.rawValue)
receipt["restored"] = restored
receipt["restored_geometry"] = screenState()
if let mode = CGDisplayCopyDisplayMode(display) { receipt["restored_mode"] = modeData(mode) }
receipt["status"] = ready && restored && childStatus == 0 ? "passed" : "failed"
save()
print(String(decoding: try JSONSerialization.data(withJSONObject: receipt, options: [.sortedKeys]), as: UTF8.self))
exit(ready && restored && childStatus == 0 ? 0 : 1)
