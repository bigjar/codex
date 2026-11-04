// Read-only, opt-in observation of QQ's search field. Never reads chat values,
// changes AX attributes, posts events or requests OS privileges.
import AppKit
import ApplicationServices

func fail(_ reason: String) -> Never { fputs("QQ observation: \(reason)\n", stderr); exit(1) }
func value(_ e: AXUIElement, _ name: String) -> CFTypeRef? {
    var result: CFTypeRef?
    return AXUIElementCopyAttributeValue(e, name as CFString, &result) == .success ? result : nil
}
func frame(_ e: AXUIElement) -> [String: Double]? {
    guard let p = value(e, kAXPositionAttribute), let s = value(e, kAXSizeAttribute),
          CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero, size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size) else { return nil }
    return ["x":point.x, "y":point.y, "width":size.width, "height":size.height]
}
guard AXIsProcessTrusted() else { fail("Existing Accessibility permission required") }
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "com.tencent.qq")
    .filter { !$0.isTerminated && $0.activationPolicy == .regular }
guard apps.count == 1 else { fail("Expected one running QQ main process") }
let app = apps[0], root = AXUIElementCreateApplication(app.processIdentifier)
guard let raw = value(root, kAXFocusedWindowAttribute), CFGetTypeID(raw) == AXUIElementGetTypeID() else { fail("QQ focused window unavailable") }
let window = raw as! AXUIElement
guard let windowBounds = frame(window) else { fail("QQ window geometry unavailable") }
var nodes = 0
func search(_ element: AXUIElement) -> AXUIElement? {
    nodes += 1; if nodes > 5000 { return nil }
    if value(element, kAXRoleAttribute) as? String == kAXTextFieldRole {
        let labels = [kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute]
            .compactMap { value(element, $0) as? String }
        if labels.contains(where: { $0 == "搜索" || $0 == "Search" }) { return element }
        // QQ removes the search placeholder while focused. Bind that anonymous
        // AXTextField to its independently observed, narrow top-left search area.
        if let f = frame(element) {
            let x = f["x"]! - windowBounds["x"]!, y = f["y"]! - windowBounds["y"]!
            if x >= 50 && x <= 300 && y >= 40 && y <= 100 &&
                f["width"]! >= 80 && f["width"]! <= 300 && f["height"]! >= 15 && f["height"]! <= 40 {
                return element
            }
        }
    }
    for child in value(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        if let found = search(child) { return found }
    }
    return nil
}
guard let field = search(window), let windowFrame = frame(window), let fieldFrame = frame(field) else { fail("QQ search field unavailable") }
var result: [String: Any] = ["app_id":"com.tencent.qq", "pid":app.processIdentifier,
    "window_frame":windowFrame, "search_frame":fieldFrame,
    "search_value":value(field, kAXValueAttribute) as? String ?? "",
    "search_focused":value(root, kAXFocusedUIElementAttribute).map { CFEqual($0, field) } ?? false]
if let raw = value(field, kAXSelectedTextRangeAttribute), CFGetTypeID(raw) == AXValueGetTypeID() {
    var range = CFRange()
    if AXValueGetValue(raw as! AXValue, .cfRange, &range) { result["selection_utf16"] = ["location":range.location,"length":range.length] }
}
if let text = value(field, kAXSelectedTextAttribute) as? String { result["selected_text"] = text }
print(String(data: try JSONSerialization.data(withJSONObject:result, options:[.sortedKeys]), encoding:.utf8)!)
