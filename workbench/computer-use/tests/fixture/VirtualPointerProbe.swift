// Opt-in test-only probe. Passive read by default. Explicit real-pointer movement
// is bounded to the already-running fixed synthetic fixture's event-probe view.
import AppKit
import ApplicationServices

private let fixtureID = "com.nexus.workbench.input-fixture"
private func failure(_ message: String) -> Never {
    fputs("Virtual pointer probe: \(message)\n", stderr)
    exit(1)
}
private func pointObject(_ point: CGPoint) -> [String: Double] { ["x": point.x, "y": point.y] }
private func buttons(_ state: CGEventSourceStateID) -> [String: Bool] {
    ["left": CGEventSource.buttonState(state, button: .left),
     "right": CGEventSource.buttonState(state, button: .right),
     "middle": CGEventSource.buttonState(state, button: .center)]
}
private func observation() -> [String: Any] {
    guard let event = CGEvent(source: nil) else { failure("Cannot observe system pointer") }
    let appKitPoint = NSEvent.mouseLocation
    let primaryTop = NSScreen.screens.first?.frame.maxY ?? 0
    return ["timestamp": Date().timeIntervalSince1970, "pointer": pointObject(event.location),
            "appkit_pointer": pointObject(CGPoint(x: appKitPoint.x, y: primaryTop - appKitPoint.y)),
            "combined_buttons": buttons(.combinedSessionState), "hid_buttons": buttons(.hidSystemState),
            "combined_flags": CGEventSource.flagsState(.combinedSessionState).rawValue,
            "hid_flags": CGEventSource.flagsState(.hidSystemState).rawValue,
            "frontmost_pid": NSWorkspace.shared.frontmostApplication?.processIdentifier ?? -1]
}
private func number(_ object: [String: Any], _ key: String) -> Double {
    guard let value = object[key] as? NSNumber, value.doubleValue.isFinite else { failure("Missing finite \(key)") }
    return value.doubleValue
}
private func safeDestination(_ x: Double, _ y: Double) -> CGPoint {
    let stateURL = URL(fileURLWithPath: NSTemporaryDirectory() + "nexus-input-fixture-state.json")
    guard let data = try? Data(contentsOf: stateURL),
          let state = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
          state["bundle_id"] as? String == fixtureID,
          let process = state["pid"] as? NSNumber, let windowID = state["window_id"] as? NSNumber,
          let frame = state["window_screen_frame"] as? [String: Any],
          let controls = state["controls_window_points"] as? [String: Any],
          let probe = controls["event_probe"] as? [String: Any] else { failure("Fixture evidence unavailable") }
    let pid = pid_t(process.int32Value)
    guard let app = NSRunningApplication(processIdentifier: pid), app.bundleIdentifier == fixtureID,
          !app.isTerminated, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
        failure("Fixed fixture must be the running frontmost app")
    }
    guard let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]],
          let current = windows.first(where: {
              ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid &&
              ($0[kCGWindowNumber as String] as? NSNumber)?.intValue == windowID.intValue
          }), let bounds = current[kCGWindowBounds as String] as? [String: Any] else {
        failure("Fixed fixture window is not visible")
    }
    for (recorded, live) in [("x", "X"), ("y", "Y"), ("width", "Width"), ("height", "Height")] {
        guard abs(number(frame, recorded) - number(bounds, live)) < 1 else { failure("Fixture geometry changed") }
    }
    guard x > number(probe, "x") + 10, y > number(probe, "y") + 10,
          x < number(probe, "x") + number(probe, "width") - 10,
          y < number(probe, "y") + number(probe, "height") - 10 else {
        failure("Real pointer test destination must be inside the fixed fixture probe")
    }
    for state in [CGEventSourceStateID.hidSystemState, .combinedSessionState] {
        guard !buttons(state).values.contains(true),
              CGEventSource.flagsState(state).intersection([.maskCommand, .maskShift, .maskAlternate, .maskControl]).isEmpty else {
            failure("Release physical/system buttons and modifiers before real pointer movement")
        }
    }
    return CGPoint(x: number(frame, "x") + x, y: number(frame, "y") + y)
}

let arguments = Array(CommandLine.arguments.dropFirst())
let result: [String: Any]
if arguments.isEmpty || arguments == ["read"] {
    result = observation()
} else if arguments.count == 3, arguments[0] == "move-fixture",
          let x = Double(arguments[1]), let y = Double(arguments[2]), x.isFinite, y.isFinite {
    let destination = safeDestination(x, y)
    let before = observation()
    guard AXIsProcessTrusted() else { failure("Existing Accessibility permission is required; this probe never prompts") }
    guard let event = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved,
                              mouseCursorPosition: destination, mouseButton: .left) else {
        failure("Cannot construct fixture mouse movement")
    }
    event.post(tap: .cghidEventTap)
    Thread.sleep(forTimeInterval: 0.08)
    result = ["before": before, "requested_pointer": pointObject(destination), "after": observation(),
              "target_bundle": fixtureID, "synthetic_test_movement": true]
} else if arguments.count == 2, arguments[0] == "cursor", let pid = Int32(arguments[1]), pid > 0 {
    // A directly spawned accessory helper is not reliably listed by LaunchServices.
    // Validate its exact executable path, rather than relaxing the PID boundary.
    typealias PIDPath = @convention(c) (Int32, UnsafeMutableRawPointer, UInt32) -> Int32
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "proc_pidpath") else {
        failure("Cannot validate the owned helper executable")
    }
    let pidPath = unsafeBitCast(symbol, to: PIDPath.self)
    var bytes = [CChar](repeating: 0, count: 4096)
    let size = bytes.withUnsafeMutableBytes { pidPath(pid, $0.baseAddress!, UInt32($0.count)) }
    guard size > 0 else { failure("Owned helper PID has exited") }
    let executable = String(cString: bytes)
    let ownRoot = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    let suffix = "NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use"
    let allowed = [ownRoot.appendingPathComponent("bin/" + suffix).path,
        NSHomeDirectory() + "/Applications/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/" + suffix,
        ownRoot.deletingLastPathComponent().appendingPathComponent("dist/desktop-virtual-cursor/NEXUS Workbench-darwin-arm64/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/" + suffix).path]
    guard allowed.contains(executable) else { failure("Cursor observation is restricted to the test's owned helper executable") }
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    result = ["helper_pid": pid, "windows": rows.filter {
        ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid
    }.map { row in
        ["window_id": row[kCGWindowNumber as String] ?? 0,
         "title": row[kCGWindowName as String] ?? "",
         "layer": row[kCGWindowLayer as String] ?? -1,
         "bounds": row[kCGWindowBounds as String] ?? [:],
         "alpha": row[kCGWindowAlpha as String] ?? 0] as [String: Any]
    }]
} else {
    failure("Usage: virtual-pointer-probe [read | move-fixture window-x window-y | cursor helper-pid]")
}
do {
    print(String(data: try JSONSerialization.data(withJSONObject: result, options: [.sortedKeys]), encoding: .utf8)!)
} catch { failure("Cannot encode observation") }
