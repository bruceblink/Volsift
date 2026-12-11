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

// NSScreen's cached work area in a long-lived CLI process can remain stale
// after CGDisplaySetDisplayMode, even though newly launched GPUI windows
// receive the new dimensions. Obtain a fresh observation in a new process.
// Cross-check the screen ID and AppKit frame against the current CG mode.
struct ScreenObservation: Codable {
    let display_id: UInt32
    let mode_id: Int
    let width: Double
    let height: Double
    let screen_width: Double
    let screen_height: Double
    let visible_width: Double
    let visible_height: Double

    func matches(displayID: UInt32, modeID: Int, width expectedWidth: Double,
                 height expectedHeight: Double) -> Bool {
        let values = [width, height, screen_width, screen_height, visible_width, visible_height,
                      expectedWidth, expectedHeight]
        return values.allSatisfy { $0.isFinite && $0 > 0 } &&
            display_id == displayID && mode_id == modeID &&
            abs(width - expectedWidth) <= 1 && abs(height - expectedHeight) <= 1 &&
            abs(screen_width - width) <= 1 && abs(screen_height - height) <= 1 &&
            visible_width <= screen_width + 1 && visible_height <= screen_height + 1
    }

    var sufficient: Bool {
        visible_width >= 1360 && visible_height >= 900
    }
}

// Only this short-lived child reads NSScreen. It neither changes a display
// mode nor launches the product. Its caller remains the temporary mode owner.
if args.count == 2 && args[1] == "--probe-display-geometry" {
    var count: UInt32 = 0
    let screens = NSScreen.screens
    guard CGGetOnlineDisplayList(0, nil, &count) == .success, count == 1,
          CGDisplayIsInMirrorSet(display) == 0,
          screens.count == 1, let screen = screens.first,
          let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber,
          number.uint32Value == display,
          let mode = CGDisplayCopyDisplayMode(display)
    else { fail("Fresh geometry probe requires the selected single display") }
    let bounds = CGDisplayBounds(display)
    let frame = screen.frame
    let visible = screen.visibleFrame
    let observation = ScreenObservation(
        display_id: display, mode_id: Int(mode.ioDisplayModeID),
        width: Double(bounds.width), height: Double(bounds.height),
        screen_width: Double(frame.width), screen_height: Double(frame.height),
        visible_width: Double(visible.width), visible_height: Double(visible.height)
    )
    print(String(decoding: try JSONEncoder().encode(observation), as: UTF8.self))
    exit(0)
}

// Exercise the real validation function, including the precise stale-cache
// failure seen in CI. No display state is mutated by these checks.
if args.count == 2 && args[1] == "--geometry-self-test" {
    let good = ScreenObservation(display_id: 1, mode_id: 9, width: 1600, height: 1200,
                                 screen_width: 1600, screen_height: 1200,
                                 visible_width: 1600, visible_height: 1113)
    let stale = ScreenObservation(display_id: 1, mode_id: 9, width: 1600, height: 1200,
                                  screen_width: 1024, screen_height: 768,
                                  visible_width: 1024, visible_height: 681)
    let small = ScreenObservation(display_id: 1, mode_id: 9, width: 1600, height: 1200,
                                  screen_width: 1600, screen_height: 1200,
                                  visible_width: 1300, visible_height: 850)
    let invalid = ScreenObservation(display_id: 1, mode_id: 9, width: 1600, height: 1200,
                                    screen_width: 1600, screen_height: 1200,
                                    visible_width: 1600, visible_height: 1300)
    func matches(_ observation: ScreenObservation) -> Bool {
        observation.matches(displayID: 1, modeID: 9, width: 1600, height: 1200)
    }
    guard matches(good), good.sufficient, !matches(stale),
          matches(small), !small.sufficient, !matches(invalid),
          !good.matches(displayID: 2, modeID: 9, width: 1600, height: 1200),
          !good.matches(displayID: 1, modeID: 10, width: 1600, height: 1200),
          !good.matches(displayID: 1, modeID: 9, width: 1920, height: 1080)
    else { fail("Display geometry validation self-test failed") }
    print("Display geometry validation self-test passed")
    exit(0)
}

guard args.count == 7, args[0].hasPrefix("/"), args[1].hasPrefix("/"), args[2].hasPrefix("/"),
      !FileManager.default.fileExists(atPath: args[1])
else { fail("usage: display-wrapper RECEIPT PYTHON DRIVER BINARY HELPER OUTPUT") }

func screenState() -> [String: Any] {
    // The parent supplies the mode and CG geometry independently. Do not
    // treat a child's successful exit alone as evidence of a settled mode.
    let bounds = CGDisplayBounds(display)
    var state: [String: Any] = ["width": bounds.width, "height": bounds.height,
                               "geometry_source": "fresh_appkit_process", "valid": false]
    guard let mode = CGDisplayCopyDisplayMode(display) else {
        state["error"] = "Current CG display mode unavailable"
        return state
    }
    let probe = Process()
    let output = Pipe()
    probe.executableURL = URL(fileURLWithPath: args[0])
    probe.arguments = ["--probe-display-geometry"]
    probe.standardOutput = output
    do {
        try probe.run()
    } catch {
        state["error"] = "Unable to launch geometry probe: \(error)"
        return state
    }
    let deadline = ProcessInfo.processInfo.systemUptime + 3
    while probe.isRunning && ProcessInfo.processInfo.systemUptime < deadline {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
    }
    guard !probe.isRunning else {
        probe.terminate()
        state["error"] = "Fresh geometry probe timed out"
        return state
    }
    let data = output.fileHandleForReading.readDataToEndOfFile()
    guard probe.terminationStatus == 0, data.count <= 4096,
          let observation = try? JSONDecoder().decode(ScreenObservation.self, from: data)
    else {
        state["error"] = "Fresh geometry probe failed or returned invalid data"
        return state
    }
    state["observed_display_id"] = observation.display_id
    state["observed_mode_id"] = observation.mode_id
    state["screen_width"] = observation.screen_width
    state["screen_height"] = observation.screen_height
    state["visible_width"] = observation.visible_width
    state["visible_height"] = observation.visible_height
    // Detect a mode transition that occurred while the child was running.
    guard let after = CGDisplayCopyDisplayMode(display), sameMode(after, mode),
          observation.matches(displayID: display, modeID: Int(mode.ioDisplayModeID),
                              width: Double(bounds.width), height: Double(bounds.height))
    else {
        state["error"] = "Fresh AppKit geometry disagrees with current CG mode"
        return state
    }
    state["valid"] = true
    state["sufficient"] = observation.sufficient
    return state
}

func sufficient(_ state: [String: Any]) -> Bool {
    state["valid"] as? Bool == true && state["sufficient"] as? Bool == true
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
      CGDisplayIsInMirrorSet(display) == 0,
      let before = receipt["before_geometry"] as? [String: Any],
      before["valid"] as? Bool == true,
      let original = CGDisplayCopyDisplayMode(display),
      before["observed_mode_id"] as? Int == Int(original.ioDisplayModeID)
else { fail("Expected one non-mirrored native display and its original mode") }
receipt["original_mode"] = modeData(original)
save()

var prepared = before
var ready = sufficient(prepared)
var readyMode: CGDisplayMode? = ready ? original : nil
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
            guard let actual = CGDisplayCopyDisplayMode(display), sameMode(actual, mode)
            else { return false }
            prepared = screenState()
            return sufficient(prepared)
        }
        // Retain the last independently observed geometry, including a
        // mismatched or insufficient work area, instead of hiding failure.
        prepared = screenState()
        ready = ready && sufficient(prepared) &&
            prepared["observed_mode_id"] as? Int == Int(mode.ioDisplayModeID)
        attempts.append(["requested_mode": modeData(mode), "result": Int(result.rawValue),
                         "actual_geometry": prepared, "ready": ready])
        receipt["attempts"] = attempts
        save()
        if ready {
            readyMode = mode
            break
        }
    }
}
prepared = screenState()
let preparedMode = CGDisplayCopyDisplayMode(display)
if let expected = readyMode, let actual = preparedMode {
    ready = ready && sufficient(prepared) && sameMode(actual, expected) &&
        prepared["observed_mode_id"] as? Int == Int(expected.ioDisplayModeID)
} else {
    ready = false
}
receipt["ready"] = ready
receipt["prepared_geometry"] = prepared
if let mode = preparedMode { receipt["prepared_mode"] = modeData(mode) }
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
var restoredGeometry = screenState()
let restored = restoreCode == .success && settle {
    guard CGDisplayCopyDisplayMode(display).map({ sameMode($0, original) }) == true
    else { return false }
    restoredGeometry = screenState()
    return restoredGeometry["valid"] as? Bool == true &&
        restoredGeometry["observed_mode_id"] as? Int == Int(original.ioDisplayModeID) &&
        CGDisplayCopyDisplayMode(display).map({ sameMode($0, original) }) == true
}
receipt["restore_result"] = Int(restoreCode.rawValue)
receipt["restored"] = restored
receipt["restored_geometry"] = restoredGeometry
if let mode = CGDisplayCopyDisplayMode(display) { receipt["restored_mode"] = modeData(mode) }
receipt["status"] = ready && restored && childStatus == 0 ? "passed" : "failed"
save()
print(String(decoding: try JSONSerialization.data(withJSONObject: receipt, options: [.sortedKeys]), as: UTF8.self))
exit(ready && restored && childStatus == 0 ? 0 : 1)
