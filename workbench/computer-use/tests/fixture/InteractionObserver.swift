// Passive test diagnostics: counts/flags only, never input contents or event taps.
import AppKit
import ApplicationServices

let types: [(String, CGEventType)] = [
    ("key_down", .keyDown), ("key_up", .keyUp), ("flags_changed", .flagsChanged),
    ("left_down", .leftMouseDown), ("right_down", .rightMouseDown), ("other_down", .otherMouseDown),
    ("scroll", .scrollWheel), ("left_drag", .leftMouseDragged),
    ("right_drag", .rightMouseDragged), ("other_drag", .otherMouseDragged)
]
func counts(_ state: CGEventSourceStateID) -> [String: UInt32] {
    Dictionary(uniqueKeysWithValues: types.map { ($0.0, CGEventSource.counterForEventType(state, eventType: $0.1)) })
}
let result: [String: Any] = [
    "combined": counts(.combinedSessionState), "hid": counts(.hidSystemState),
    "combined_flags": CGEventSource.flagsState(.combinedSessionState).rawValue,
    "hid_flags": CGEventSource.flagsState(.hidSystemState).rawValue,
    "frontmost_pid": NSWorkspace.shared.frontmostApplication?.processIdentifier ?? -1,
    "timestamp": Date().timeIntervalSince1970
]
print(String(data: try JSONSerialization.data(withJSONObject: result, options: .sortedKeys), encoding: .utf8)!)
