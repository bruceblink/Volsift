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
      args[1] == "list" || args[1] == "invoke" else { fail("usage: list PID | invoke PID ID") }
guard AXIsProcessTrusted() else { fail("Accessibility trust unavailable; no permission requested or modified") }
let app = AXUIElementCreateApplication(pid)
guard let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement],
      !windows.isEmpty else { fail("No accessible window for test process", 3) }
guard windows.count == 1 else { fail("Expected exactly one accessible test window") }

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
    let result = AXUIElementPerformAction(matches[0], kAXPressAction as CFString)
    guard result == .success else { fail("AXPress failed: \(result.rawValue)") }
    print("invoked")
} else {
    guard args.count == 3 else { fail("Unexpected argument") }
    let data = try JSONSerialization.data(withJSONObject: ["pid": Int(pid), "nodes": nodes], options: [.sortedKeys])
    print(String(decoding: data, as: UTF8.self))
}
