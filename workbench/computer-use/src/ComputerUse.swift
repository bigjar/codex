import AppKit
import ApplicationServices
import ScreenCaptureKit

// Workbench-owned helper. It only accepts fixed actions; no scripts or shell commands.
struct HelperError: Error, CustomStringConvertible {
    let description: String
    var uncertain = false
}

func require(_ condition: Bool, _ message: String) throws {
    if !condition { throw HelperError(description: message) }
}

func string(_ input: [String: Any], _ name: String) throws -> String {
    guard let result = input[name] as? String, !result.isEmpty else {
        throw HelperError(description: "Missing \(name)")
    }
    return result
}

func number(_ input: [String: Any], _ name: String) throws -> Double {
    guard let result = input[name] as? NSNumber,
          CFGetTypeID(result) != CFBooleanGetTypeID(), result.doubleValue.isFinite else {
        throw HelperError(description: "Invalid \(name)")
    }
    return result.doubleValue
}

func windowID(_ input: [String: Any]) throws -> CGWindowID {
    let value = try number(input, "window_id")
    try require(value > 0 && value <= Double(UInt32.max) && value.rounded() == value, "Invalid window_id")
    return CGWindowID(value)
}

func localPoint(_ input: [String: Any], _ frame: CGRect) throws -> CGPoint {
    let x = try number(input, "x"), y = try number(input, "y")
    try require(x >= 0 && y >= 0 && x < frame.width && y < frame.height, "Coordinates outside selected window")
    return CGPoint(x: frame.minX + x, y: frame.minY + y)
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func axFrame(_ element: AXUIElement) -> CGRect? {
    guard let position = attribute(element, kAXPositionAttribute), let size = attribute(element, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero, dimensions = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
          AXValueGetValue(size as! AXValue, .cgSize, &dimensions) else { return nil }
    return CGRect(origin: point, size: dimensions)
}

func sameFrame(_ left: CGRect, _ right: CGRect) -> Bool {
    abs(left.minX - right.minX) < 2 && abs(left.minY - right.minY) < 2 &&
        abs(left.width - right.width) < 2 && abs(left.height - right.height) < 2
}

func eligibleWindow(ownerPID: pid_t?, appPID: pid_t, layer: Int, frame: CGRect,
                    onScreen: Bool) -> Bool {
    ownerPID == appPID && layer == 0 && onScreen && frame.width > 1 && frame.height > 1
}

struct InteractionRevision: Equatable {
    let counters: [UInt32]
    static func read() -> InteractionRevision {
        // Counts only; no keyboard contents, event tap or input-monitoring permission.
        let types: [CGEventType] = [.keyDown, .keyUp, .flagsChanged, .leftMouseDown,
            .rightMouseDown, .otherMouseDown, .scrollWheel, .leftMouseDragged,
            .rightMouseDragged, .otherMouseDragged]
        return InteractionRevision(counters: types.map {
            CGEventSource.counterForEventType(.combinedSessionState, eventType: $0)
        })
    }
}

func jpegEvidence(_ original: CGImage) throws -> (Data, Int, Int) {
    var scale = min(1, 1600 / Double(max(original.width, original.height)))
    for _ in 0..<5 {
        let width = max(1, Int(Double(original.width) * scale))
        let height = max(1, Int(Double(original.height) * scale))
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw HelperError(description: "Cannot scale screenshot")
        }
        context.interpolationQuality = .high
        context.draw(original, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let image = context.makeImage() else { throw HelperError(description: "Cannot encode screenshot") }
        let representation = NSBitmapImageRep(cgImage: image)
        for quality in [0.65, 0.45, 0.25, 0.1] {
            if let bytes = representation.representation(using: .jpeg, properties: [.compressionFactor: quality]),
               bytes.count <= 500_000 { return (bytes, width, height) }
        }
        scale *= 0.75
    }
    throw HelperError(description: "Screenshot exceeds the image evidence limit")
}

@MainActor
final class ComputerUse {
    struct Snapshot {
        let appID: String
        let pid: pid_t
        let windowID: CGWindowID
        let frame: CGRect
        let revision: String
        let createdAt: Date
        let interaction: InteractionRevision
        let axText: String
        var targets: [Int: CGRect] = [:]
    }
    var last: Snapshot?
    private let cursor = VirtualCursor()
    private let permissions = DesktopPermissions()

    func status() -> [String: Any] {
        ["platform": "macos", "minimum_macos": "14.0", "accessibility": AXIsProcessTrusted(),
         "screen_capture": CGPreflightScreenCaptureAccess(), "pid": ProcessInfo.processInfo.processIdentifier,
         "helper_bundle_path": Bundle.main.bundleURL.path]
    }

    func application(_ id: String, pid: pid_t? = nil) throws -> NSRunningApplication {
        if let pid {
            let observed = pid > 0 ? NSRunningApplication(processIdentifier: pid) : nil
            guard pid > 0, let app = observed,
                  !app.isTerminated, app.bundleIdentifier == id, app.activationPolicy == .regular else {
                throw HelperError(description: "Selected application is unavailable or ambiguous for saved PID \(pid), app \(id), live \(observed?.bundleIdentifier ?? "nil"), policy \(observed?.activationPolicy.rawValue ?? -1), terminated \(observed?.isTerminated ?? true)")
            }
            return app
        }
        let observed = NSRunningApplication.runningApplications(withBundleIdentifier: id)
        let candidates = observed
            .filter { !$0.isTerminated && $0.activationPolicy == .regular }
        try require(candidates.count == 1, "Selected application is unavailable or ambiguous (\(candidates.count) eligible processes; observed \(observed.map { "\($0.processIdentifier):policy=\($0.activationPolicy.rawValue):terminated=\($0.isTerminated)" }.joined(separator: ",")))")
        return candidates[0]
    }

    func windows(_ appID: String, pid: pid_t? = nil) async throws -> [SCWindow] {
        try permissions.requireGranted()
        // Enumerate capture candidates before checking WindowServer visibility and
        // the approved process identity, rather than trusting a bundle-name string.
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
        let candidates = content.applications.filter {
            $0.bundleIdentifier == appID && (pid == nil || $0.processID == pid)
        }
        let pids = Set(candidates.map(\.processID))
        try require(pids.count == 1, "Selected application is unavailable or ambiguous in current capture inventory")
        let appPID = pids.first!
        let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], 0)
            as? [[String: Any]] ?? []
        let visible = Set(rows.compactMap { row -> CGWindowID? in
            guard (row[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == appPID else { return nil }
            return (row[kCGWindowNumber as String] as? NSNumber)?.uint32Value
        })
        return content.windows.filter {
            eligibleWindow(ownerPID: $0.owningApplication?.processID, appPID: appPID,
                           layer: $0.windowLayer, frame: $0.frame, onScreen: visible.contains($0.windowID))
        }.sorted { $0.windowID < $1.windowID }
    }

    func focus(_ appID: String) async throws -> [String: Any] {
        last = nil
        try InputLifetime.shared.requireOpen()
        try permissions.requireGranted()
        let app = try application(appID)
        guard let url = app.bundleURL else { throw HelperError(description: "Selected application has no bundle URL") }
        // A reopen event restores an existing app's main window; activate() alone does not.
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        configuration.createsNewApplicationInstance = false
        let reopened = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
        try InputLifetime.shared.requireOpen(uncertain: true)
        try require(reopened.processIdentifier == app.processIdentifier,
                    "Application restarted while focusing; read the application list again")
        if AXIsProcessTrusted() {
            let root = AXUIElementCreateApplication(app.processIdentifier)
            AXUIElementSetMessagingTimeout(root, 1)
            if let selected = attribute(root, kAXFocusedWindowAttribute) ?? attribute(root, kAXMainWindowAttribute),
               CFGetTypeID(selected) == AXUIElementGetTypeID() {
                let window = selected as! AXUIElement
                if (attribute(window, kAXMinimizedAttribute) as? Bool) == true {
                    try InputLifetime.shared.requireOpen(uncertain: true)
                    try require(AXUIElementSetAttributeValue(window, kAXMinimizedAttribute as CFString,
                                                            kCFBooleanFalse) == .success,
                                "Selected window could not be restored")
                }
                try InputLifetime.shared.requireOpen(uncertain: true)
                _ = AXUIElementPerformAction(window, kAXRaiseAction as CFString)
            }
        }
        // Activation is asynchronous. Do not claim focus until macOS confirms it.
        for _ in 0..<40 {
            try InputLifetime.shared.requireOpen(uncertain: true)
            if NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier {
                return ["app_id": appID, "requires_snapshot": true]
            }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        throw HelperError(description: "Selected application did not become frontmost")
    }

    func accessibilityWindow(_ pid: pid_t, frame: CGRect) throws -> AXUIElement {
        try require(AXIsProcessTrusted(), "Accessibility permission is required; use the permission button")
        let root = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(root, 1)
        let values = attribute(root, kAXWindowsAttribute) as? [AXUIElement] ?? []
        let matches = values.filter { axFrame($0).map { sameFrame($0, frame) } ?? false }
        try require(matches.count == 1, "Selected window cannot be identified through Accessibility")
        return matches[0]
    }

    struct AccessibilityView {
        let text: String
        let targets: [Int: CGRect]
    }
    func tree(_ root: AXUIElement) -> AccessibilityView {
        var lines: [String] = [], count = 0, characters = 0
        var targets: [Int: CGRect] = [:]
        func visit(_ element: AXUIElement, _ depth: Int) {
            if depth > 8 || count >= 200 || characters >= 20_000 { return }
            count += 1
            let role = attribute(element, kAXRoleAttribute) as? String ?? "element"
            let subrole = attribute(element, kAXSubroleAttribute) as? String ?? ""
            var fields = [role]
            if subrole != "AXSecureTextField" {
                for name in [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute] {
                    if let value = attribute(element, name) as? String, !value.isEmpty {
                        fields.append(String(value.prefix(300)).replacingOccurrences(of: "\n", with: " "))
                    }
                }
            } else { fields.append("[secure field]") }
            if let frame = axFrame(element), frame.width > 0 && frame.height > 0 { targets[count] = frame }
            let line = String(repeating: "  ", count: depth) + "[\(count)] " + fields.joined(separator: " · ")
            lines.append(line); characters += line.count
            for child in (attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []).prefix(80) {
                visit(child, depth + 1)
            }
        }
        visit(root, 0)
        if count >= 200 || characters >= 20_000 { lines.append("[tree truncated]") }
        return AccessibilityView(text: String(lines.joined(separator: "\n").prefix(20_000)), targets: targets)
    }

    func snapshot(_ input: [String: Any]) async throws -> [String: Any] {
        last = nil
        let interaction = InteractionRevision.read()
        let appID = try string(input, "app_id")
        try permissions.requireGranted()
        let choices = try await windows(appID)
        guard let pid = choices.first?.owningApplication?.processID else {
            throw HelperError(description: "Selected application has no visible capturable window")
        }
        let selected: SCWindow
        if input["window_id"] != nil {
            let id = try windowID(input)
            guard let window = choices.first(where: { $0.windowID == id }) else {
                throw HelperError(description: "Selected window is unavailable")
            }
            selected = window
        } else {
            let root = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(root, 1)
            let focused = attribute(root, kAXFocusedWindowAttribute) ?? attribute(root, kAXMainWindowAttribute)
            let focusedFrame = focused.flatMap { CFGetTypeID($0) == AXUIElementGetTypeID() ? axFrame($0 as! AXUIElement) : nil }
            guard let window = choices.first(where: { candidate in focusedFrame.map { sameFrame(candidate.frame, $0) } ?? false })
                ?? choices.first(where: { $0.isActive }) ?? choices.first else {
                throw HelperError(description: "No capturable window found for the selected application; use computer_focus to reopen or restore it, then read a new snapshot. This does not prove the application is closed.")
            }
            selected = window
        }
        let frame = selected.frame
        try require(frame.width <= 4096 && frame.height <= 4096, "Selected window is too large")
        let axWindow = try accessibilityWindow(pid, frame: frame)
        let observed = tree(axWindow)
        let description = observed.text
        let config = SCStreamConfiguration()
        config.width = Int(frame.width.rounded(.up)); config.height = Int(frame.height.rounded(.up))
        config.showsCursor = false; config.scalesToFit = true; config.ignoreShadowsSingleWindow = true
        config.captureResolution = .nominal
        let image = try await SCScreenshotManager.captureImage(
            contentFilter: SCContentFilter(desktopIndependentWindow: selected), configuration: config)
        let (bytes, imageWidth, imageHeight) = try jpegEvidence(image)
        // Capturing/AX reads await external applications. Recheck before minting an actionable revision.
        let current = try await windows(appID, pid: pid)
        try require(current.contains { $0.windowID == selected.windowID && sameFrame($0.frame, frame) },
                    "Window changed during snapshot; read a new snapshot")
        let currentTree = tree(axWindow)
        try require(interaction == InteractionRevision.read() && description == currentTree.text && observed.targets == currentTree.targets,
                    "Window contents or desktop input changed during snapshot; read a new snapshot")
        let revision = UUID().uuidString
        last = Snapshot(appID: appID, pid: pid, windowID: selected.windowID,
                        frame: frame, revision: revision, createdAt: Date(),
                        interaction: interaction, axText: description, targets: observed.targets)
        return ["app_id": appID, "window_id": selected.windowID, "revision": revision,
                "title": selected.title ?? "", "ax_text": description,
                "point_width": frame.width, "point_height": frame.height,
                "elements": observed.targets.keys.sorted().compactMap { index -> [String: Any]? in
                    let visible = observed.targets[index]!.intersection(frame)
                    if visible.isNull || visible.width <= 0 || visible.height <= 0 { return nil }
                    return ["element_index": index, "x": visible.minX - frame.minX,
                            "y": visible.minY - frame.minY, "width": visible.width, "height": visible.height]
                },
                "frontmost": isFrontmost(pid),
                "windows": choices.prefix(30).map { ["window_id": $0.windowID, "title": $0.title ?? "",
                    "width": $0.frame.width, "height": $0.frame.height] as [String: Any] },
                "screenshot": ["data": bytes.base64EncodedString(), "mime_type": "image/jpeg",
                               "width": imageWidth, "height": imageHeight]]
    }

    func validateContext(_ saved: Snapshot, interaction: InteractionRevision, axText: String) throws {
        // Model generation and provider backoff can exceed 30 seconds. Time alone
        // does not invalidate a still-current view; observable changes do.
        try require(saved.interaction == interaction,
                    "Desktop input changed since the snapshot; read a new snapshot")
        try require(saved.axText == axText,
                    "Window contents changed since the snapshot; read a new snapshot")
    }

    func isFrontmost(_ pid: pid_t) -> Bool {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.2)
        return attribute(app, kAXFrontmostAttribute) as? Bool == true
    }

    func prepareAction(_ input: [String: Any]) async throws -> Snapshot {
        let appID = try string(input, "app_id"), id = try windowID(input), revision = try string(input, "revision")
        guard let saved = last, saved.appID == appID, saved.windowID == id, saved.revision == revision else {
            throw HelperError(description: "Action requires the latest snapshot revision for this window")
        }
        last = nil // Every action attempt consumes its revision, including rejected stale state.
        try InputLifetime.shared.requireOpen()
        try require(saved.pid > 0, "Selected application is unavailable or ambiguous for saved PID")
        try require(saved.interaction == InteractionRevision.read(),
                    "Desktop input changed since the snapshot; read a new snapshot")
        try permissions.requireGranted()
        let visible = try await windows(appID, pid: saved.pid)
        try require(visible.contains { $0.windowID == id && sameFrame($0.frame, saved.frame) },
                    "Window changed; read a new snapshot")
        try require(isFrontmost(saved.pid),
                    "Selected application is not frontmost; explicitly focus it and read a new snapshot")
        let selected = try accessibilityWindow(saved.pid, frame: saved.frame)
        let root = AXUIElementCreateApplication(saved.pid)
        guard let focused = attribute(root, kAXFocusedWindowAttribute), CFGetTypeID(focused) == AXUIElementGetTypeID(),
              CFEqual(focused, selected), let frame = axFrame(focused as! AXUIElement), sameFrame(frame, saved.frame) else {
            throw HelperError(description: "Selected window is not focused; read a new snapshot")
        }
        let currentTree = tree(selected)
        try validateContext(saved, interaction: InteractionRevision.read(), axText: currentTree.text)
        try require(saved.targets == currentTree.targets, "Accessibility element bounds changed; read a new snapshot")
        return saved
    }

    func action(_ input: [String: Any], _ name: String) async throws -> [String: Any] {
        let saved = try await prepareAction(input)
        var parameters = input
        if name == "click", input["element_index"] != nil {
            let raw = try number(input, "element_index")
            try require(raw >= 1 && raw <= 200 && raw.rounded() == raw, "Invalid element_index")
            guard let target = saved.targets[Int(raw)] else { throw HelperError(description: "Element is not present in the latest Accessibility snapshot") }
            let visible = target.intersection(saved.frame)
            try require(!visible.isNull && visible.width > 0 && visible.height > 0, "Selected element is outside the window")
            parameters["x"] = visible.midX - saved.frame.minX
            parameters["y"] = visible.midY - saved.frame.minY
        }
        var plan = try inputPlan(parameters, name: name, frame: saved.frame)
        try plan.bind(windowID: saved.windowID, frame: saved.frame)
        // Do not inherit a physical modifier key, or turn ordinary input into a shortcut.
        let modifiers: CGEventFlags = [.maskCommand, .maskControl, .maskAlternate, .maskShift]
        try require(CGEventSource.flagsState(.combinedSessionState).intersection(modifiers).isEmpty,
                    "Release physical modifier keys before computer input")
        try require(isFrontmost(saved.pid),
                    "Application focus changed before input")
        try require(saved.interaction == InteractionRevision.read(),
                    "Desktop input changed before input; read a new snapshot")
        var started = false
        InputLifetime.shared.begin(pid: saved.pid)
        defer { cursor.hide(); InputLifetime.shared.end() }
        do {
            for step in plan.steps {
                try require(isFrontmost(saved.pid),
                            "Application focus changed during input")
                try Task.checkCancellation()
                cursor.update(step.event, windowID: saved.windowID)
                try InputLifetime.shared.post(step.event)
                started = true
                if step.delay > 0 { try await Task.sleep(nanoseconds: step.delay) }
            }
        } catch {
            if started {
                // The operation may have been partly accepted. Release held inputs and
                // report unknown; the host must read back rather than replay it.
                InputLifetime.shared.release()
                throw HelperError(description: "Input interrupted after posting: \(error)", uncertain: true)
            }
            throw error
        }
        // Event posting is not proof that an application accepted input. Callers must read back.
        return ["app_id": saved.appID, "window_id": saved.windowID, "action": name,
                "sent": true, "requires_snapshot": true]
    }

    func execute(_ input: [String: Any]) async throws -> [String: Any] {
        let name = try string(input, "action")
        let common: Set<String> = ["action", "app_id", "window_id", "revision"]
        let allowed: Set<String>
        switch name {
        case "click": allowed = common.union(["x", "y", "element_index", "mouse_button", "click_count", "key", "duration_ms"])
        case "drag": allowed = common.union(["from", "to", "key", "duration_ms"])
        case "key": allowed = common.union(["key", "duration_ms"])
        case "type": allowed = common.union(["text"])
        case "scroll": allowed = common.union(["x", "y", "delta_y"])
        case "snapshot": allowed = ["action", "app_id", "window_id"]
        case "focus": allowed = ["action", "app_id"]
        case "request_permissions": allowed = ["action", "automatic"]
        default: allowed = ["action"]
        }
        try require(input.keys.allSatisfy { allowed.contains($0) }, "Unknown action parameter")
        for field in ["key", "mouse_button"] where input[field] != nil {
            _ = try string(input, field)
        }
        switch name {
        case "status": return status()
        case "request_permissions":
            last = nil
            if let raw = input["automatic"] {
                guard let value = raw as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else {
                    throw HelperError(description: "automatic must be boolean")
                }
            }
            return status().merging(try permissions.request(automatic: input["automatic"] as? Bool ?? false)) { _, new in new }
        case "apps":
            return ["apps": NSWorkspace.shared.runningApplications.filter {
                $0.activationPolicy == .regular && !$0.isTerminated && $0.bundleIdentifier != nil
            }.prefix(100).map { ["app_id": $0.bundleIdentifier!, "name": $0.localizedName ?? "",
                "pid": $0.processIdentifier, "frontmost": $0.isActive] as [String: Any] }]
        case "snapshot":
            try InputLifetime.shared.requireOpen()
            return try await snapshot(input)
        case "focus":
            return try await focus(string(input, "app_id"))
        case "click", "scroll", "type", "key", "drag": return try await action(input, name)
        default: throw HelperError(description: "Unsupported action")
        }
    }
}

@main
struct HelperMain {
    @MainActor static func main() {
        // AppKit windows and NSWorkspace notifications require the native main
        // run loop. Swift's standalone async-main dispatch loop is insufficient.
        if CommandLine.arguments.contains("--self-test") || CommandLine.arguments.contains("--history-self-test") {
            Task { await run(); exit(0) }
            RunLoop.main.run()
            return
        }
        _ = NSApplication.shared
        NSApp.setActivationPolicy(.accessory)
        Task { await run(); exit(0) }
        NSApp.run()
    }

    @MainActor static func run() async {
        if CommandLine.arguments.contains("--history-self-test") {
            do { try runHistorySelfTest() } catch { fputs("\(error)\n", stderr); exit(1) }
            return
        }
        if CommandLine.arguments.contains("--history-only") { await runHistoryOnly(); return }
        if CommandLine.arguments.contains("--self-test") {
            do {
                try require(DesktopPermission.missing(accessibility: false, screenCapture: false) == .accessibility
                    && DesktopPermission.missing(accessibility: true, screenCapture: false) == .screenCapture
                    && DesktopPermission.missing(accessibility: false, screenCapture: true) == .accessibility
                    && DesktopPermission.missing(accessibility: true, screenCapture: true) == nil,
                    "Permission guidance order failed")
                var attempts = PermissionAttempts()
                try require(attempts.claim(.accessibility, automatic: true)
                    && !attempts.claim(.accessibility, automatic: true)
                    && attempts.claim(.screenCapture, automatic: true)
                    && !attempts.claim(.screenCapture, automatic: true)
                    && attempts.claim(.accessibility, automatic: false)
                    && !attempts.claim(nil, automatic: false), "Permission guidance repeats or cannot retry")
                try require(sameFrame(CGRect(x: 1, y: 2, width: 3, height: 4), CGRect(x: 1, y: 2, width: 3, height: 4)), "Frame identity failed")
                let point = try localPoint(["x": 5, "y": 8], CGRect(x: 100, y: 200, width: 50, height: 30))
                try require(point == CGPoint(x: 105, y: 208), "Coordinate mapping failed")
                var rejected = false
                do { _ = try localPoint(["x": 50, "y": 0], CGRect(x: 0, y: 0, width: 50, height: 30)) } catch { rejected = true }
                try require(rejected && extendedKeyCodes["enter"] == 36, "Action bounds failed")
                let shortcut = try KeyChord.parse(" super + Shift + a ")
                try require(shortcut.key == 0 && shortcut.flags == [.maskCommand, .maskShift], "Key aliases failed")
                rejected = false
                do { _ = try KeyChord.parse("Cmd+Command+a") } catch { rejected = true }
                try require(rejected, "Duplicate shortcut modifier accepted")
                rejected = false
                do { _ = try KeyChord.parse("a+b") } catch { rejected = true }
                try require(rejected, "Multiple character keys accepted")
                var double = try inputPlan(["x": 5, "y": 8, "click_count": 2, "mouse_button": "right", "key": "Shift"], name: "click", frame: CGRect(x: 100, y: 200, width: 50, height: 30))
                let presses = double.steps.filter { $0.event.type == .rightMouseDown }
                let releases = double.steps.filter { $0.event.type == .rightMouseUp }
                try require(presses.count == 2 && releases.count == 2 && presses[1].event.getIntegerValueField(.mouseEventClickState) == 2 && presses.allSatisfy { $0.event.flags == .maskShift }, "Mouse click sequence failed")
                try double.bind(windowID: 123, frame: CGRect(x: 100, y: 200, width: 50, height: 30))
                let boundButtons = double.steps.filter { [.rightMouseDown, .rightMouseUp].contains($0.event.type) }
                try require(boundButtons.allSatisfy {
                    $0.event.getIntegerValueField(.mouseEventWindowUnderMousePointer) == 123
                        && $0.event.getIntegerValueField(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent) == 123
                }, "Target window event metadata failed")
                try require(boundButtons.allSatisfy { $0.event.getIntegerValueField(.mouseEventSubtype) == 3 },
                            "Targeted mouse subtype failed")
                var cleanup = HeldInputState()
                try cleanup.observe(boundButtons[0].event)
                try require(cleanup.releases.count == 1 && NSEvent(cgEvent: cleanup.releases[0])?.windowNumber == 123,
                            "Targeted cancellation lost native window identity")
                var scroll = try inputPlan(["x": 5, "y": 8, "delta_y": 80], name: "scroll",
                    frame: CGRect(x: 100, y: 200, width: 50, height: 30))
                try scroll.bind(windowID: 123, frame: CGRect(x: 100, y: 200, width: 50, height: 30))
                guard let wheel = NSEvent(cgEvent: scroll.steps.last!.event) else {
                    throw HelperError(description: "Targeted scroll did not convert to NSEvent")
                }
                try require(wheel.windowNumber == 123 && wheel.type == .scrollWheel
                    && wheel.scrollingDeltaY == -80 && wheel.hasPreciseScrollingDeltas,
                    "Targeted scroll window/delta metadata failed")
                let drag = try inputPlan(["from": [1, 1], "to": [49, 29], "duration_ms": 500], name: "drag", frame: CGRect(x: 100, y: 200, width: 50, height: 30))
                let moves = drag.steps.filter { $0.event.type == .leftMouseDragged }
                try require(moves.count >= 10 && moves.last?.event.location == CGPoint(x: 149, y: 229) && drag.steps.last?.event.type == .leftMouseUp, "Drag endpoints/release failed")
                rejected = false
                do { _ = try inputPlan(["from": [0, 0], "to": [50, 0]], name: "drag", frame: CGRect(x: 0, y: 0, width: 50, height: 30)) } catch { rejected = true }
                try require(rejected, "Out-of-window drag accepted")
                let typed = try inputPlan(["text": String(repeating: "中😀", count: 20) + "\n\t尾"], name: "type", frame: .zero)
                var held = HeldInputState()
                try held.observe(typed.steps[0].event)
                try require(held.releases.count == 1 && held.releases[0].type == .keyUp,
                            "Interrupted Unicode input has no release")
                try held.observe(typed.steps[1].event)
                try require(held.releases.isEmpty, "Finished text input still held")
                for step in drag.steps.prefix(3) { try held.observe(step.event) }
                try require(held.releases.count == 1 && held.releases[0].type == .leftMouseUp
                            && held.releases[0].location == drag.steps[2].event.location,
                            "Cancelled drag uses an unvisited endpoint")
                try require(typed.steps.contains { $0.event.getIntegerValueField(.keyboardEventKeycode) == 36 } && typed.steps.contains { $0.event.getIntegerValueField(.keyboardEventKeycode) == 48 }, "Multiline text sequence failed")
                let longest = try inputPlan(["text": String(repeating: "\n", count: 2000)], name: "type", frame: .zero)
                try require(longest.steps.reduce(UInt64(0)) { $0 + $1.delay } <= 8_000_000_000, "Text scheduling exceeds driver budget")
                rejected = false
                do { _ = try number(["x": true], "x") } catch { rejected = true }
                try require(rejected, "Boolean coordinate accepted")
                let ordinary = CGRect(x: 100, y: 200, width: 800, height: 600)
                try require(eligibleWindow(ownerPID: 42, appPID: 42, layer: 0, frame: ordinary, onScreen: true),
                            "Approved process window excluded")
                try require(!eligibleWindow(ownerPID: 43, appPID: 42, layer: 0, frame: ordinary, onScreen: true)
                            && !eligibleWindow(ownerPID: nil, appPID: 42, layer: 0, frame: ordinary, onScreen: true)
                            && !eligibleWindow(ownerPID: 42, appPID: 42, layer: 102, frame: ordinary, onScreen: true)
                            && !eligibleWindow(ownerPID: 42, appPID: 42, layer: 0, frame: ordinary, onScreen: false),
                            "Unapproved, menu or off-screen window accepted")
                let helper = ComputerUse()
                let observed = InteractionRevision(counters: [10, 20, 30])
                // Regression: an otherwise unchanged snapshot from two minutes ago
                // must survive slow model generation. No input is posted in this test.
                let old = ComputerUse.Snapshot(appID: "fixture.app", pid: 42, windowID: 1,
                    frame: ordinary, revision: "fixture", createdAt: Date(timeIntervalSinceNow: -120),
                    interaction: observed, axText: "AX fixture")
                try helper.validateContext(old, interaction: observed, axText: "AX fixture")
                rejected = false
                do { try helper.validateContext(old, interaction: InteractionRevision(counters: [11, 20, 30]), axText: "AX fixture") } catch { rejected = true }
                try require(rejected, "Desktop input did not invalidate snapshot")
                rejected = false
                do { try helper.validateContext(old, interaction: observed, axText: "AX other recipient") } catch { rejected = true }
                try require(rejected, "Changed window contents did not invalidate snapshot")
                helper.last = ComputerUse.Snapshot(appID: "com.nexus.invalid.test", pid: -1, windowID: 1,
                    frame: ordinary, revision: "delayed", createdAt: Date(timeIntervalSinceNow: -120),
                    interaction: InteractionRevision.read(), axText: "fixture")
                rejected = false
                do {
                    _ = try await helper.prepareAction(["app_id": "com.nexus.invalid.test", "window_id": 1, "revision": "delayed"])
                } catch let error as HelperError {
                    // Full preparation must reject the unavailable fixture/permission,
                    // not its age. It must consume the revision without posting input.
                    rejected = error.description.hasPrefix("Selected application is unavailable or ambiguous")
                        || error.description == "Accessibility permission is required"
                        || error.description == "Desktop input changed since the snapshot; read a new snapshot"
                }
                try require(rejected && helper.last == nil, "Delayed snapshot was rejected by age or revision was retained")
                guard let canvas = CGContext(data: nil, width: 2048, height: 1024, bitsPerComponent: 8,
                                             bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                             bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
                    throw HelperError(description: "Self-test image initialization failed")
                }
                canvas.setFillColor(CGColor(red: 1, green: 0.2, blue: 0.1, alpha: 1))
                canvas.fill(CGRect(x: 0, y: 0, width: 2048, height: 1024))
                let (jpeg, width, height) = try jpegEvidence(canvas.makeImage()!)
                try require(jpeg.count <= 500_000 && jpeg.starts(with: [0xff, 0xd8, 0xff]) && width == 1600 && height == 800,
                            "Image evidence scaling failed")
                print("self-test passed")
            } catch { fputs("\(error)\n", stderr); exit(1) }
            return
        }
        let helper = ComputerUse()
        signal(SIGTERM, SIG_IGN)
        let termination = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .global())
        termination.setEventHandler { InputLifetime.shared.terminate() }
        termination.resume()
        defer { termination.cancel() }
        // Keep stdin/EOF observation off the UI actor. Requests still execute
        // sequentially; transport loss stops an in-flight gesture immediately.
        let lines = AsyncStream<String> { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                while let line = readLine() { continuation.yield(line) }
                InputLifetime.shared.closeTransport()
                continuation.finish()
            }
        }
        for await line in lines {
            var response: [String: Any]
            do {
                try require(line.utf8.count <= 65_536, "Request exceeds 64 KB")
                guard let input = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any] else {
                    throw HelperError(description: "Request must be a JSON object")
                }
                response = ["ok": true, "result": try await helper.execute(input)]
            } catch let error as HelperError {
                response = ["ok": false, "error": error.description, "uncertain": error.uncertain]
            } catch {
                response = ["ok": false, "error": String(describing: error), "uncertain": false]
            }
            if let bytes = try? JSONSerialization.data(withJSONObject: response, options: [.sortedKeys]),
               let text = String(data: bytes, encoding: .utf8) { print(text); fflush(stdout) }
        }
    }
}
