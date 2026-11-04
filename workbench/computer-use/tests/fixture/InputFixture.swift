import AppKit

private func rectObject(_ rect: NSRect) -> [String: Double] {
    ["x": rect.origin.x, "y": rect.origin.y, "width": rect.width, "height": rect.height]
}

private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

private final class ProbeView: NSView {
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    var handleCenter = NSPoint(x: 80, y: 80)
    var dragOffset: NSPoint?
    var dragMoved = false
    var dragStarts = 0
    var dragCompletions = 0
    var lastClickCount = 0
    var lastButton = -1
    var changed: (() -> Void)?
    var handleRect: NSRect { NSRect(x: handleCenter.x - 22, y: handleCenter.y - 22, width: 44, height: 44) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel("Event probe and draggable blue handle")
        setAccessibilityHelp("Drag the blue square inside this area. Mouse buttons and click counts are recorded.")
    }
    required init?(coder: NSCoder) { fatalError("No storyboard") }
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 0.95, alpha: 1).setFill()
        bounds.fill()
        NSColor.systemBlue.setFill()
        NSBezierPath(roundedRect: handleRect, xRadius: 6, yRadius: 6).fill()
        let label = "Drag blue square. Also test left, double and right clicks."
        label.draw(at: NSPoint(x: 14, y: 12), withAttributes: [.font: NSFont.systemFont(ofSize: 13), .foregroundColor: NSColor.black])
    }
    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        lastButton = event.buttonNumber
        lastClickCount = event.clickCount
        let point = convert(event.locationInWindow, from: nil)
        if handleRect.contains(point) {
            dragOffset = NSPoint(x: point.x - handleCenter.x, y: point.y - handleCenter.y)
            dragMoved = false
            dragStarts += 1
        }
        changed?()
    }
    override func mouseDragged(with event: NSEvent) {
        guard let offset = dragOffset else { return }
        let point = convert(event.locationInWindow, from: nil)
        handleCenter = NSPoint(x: min(max(point.x - offset.x, 22), bounds.width - 22),
                               y: min(max(point.y - offset.y, 22), bounds.height - 22))
        dragMoved = true
        needsDisplay = true
        changed?()
    }
    override func mouseUp(with event: NSEvent) {
        if dragOffset != nil && dragMoved { dragCompletions += 1 }
        dragOffset = nil
        dragMoved = false
        changed?()
    }
    override func rightMouseDown(with event: NSEvent) {
        lastButton = event.buttonNumber
        lastClickCount = event.clickCount
        changed?()
    }
    override func rightMouseUp(with event: NSEvent) { changed?() }
    override func otherMouseDown(with event: NSEvent) {
        lastButton = event.buttonNumber
        lastClickCount = event.clickCount
        changed?()
    }
    override func otherMouseUp(with event: NSEvent) { changed?() }
    override func keyDown(with event: NSEvent) { changed?() }
    func reset() {
        handleCenter = NSPoint(x: 80, y: 80)
        dragOffset = nil
        dragMoved = false
        dragStarts = 0
        dragCompletions = 0
        lastClickCount = 0
        lastButton = -1
        needsDisplay = true
    }
}

private final class FixtureDelegate: NSObject, NSApplicationDelegate, NSTextViewDelegate, NSWindowDelegate {
    private var window: NSWindow!
    private var textView: NSTextView!
    private var scrollView: NSScrollView!
    private var probe: ProbeView!
    private var status: NSTextField!
    private var resetButton: NSButton!
    private var monitor: Any?
    private var events: [[String: Any]] = []
    private var eventSequence = 0
    private var resetGeneration = 0
    private var textChanges = 0
    private var writeScheduled = false
    private var writeError: String?
    private let stateURL: URL

    init(stateURL: URL) {
        self.stateURL = stateURL
        super.init()
    }
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        let menu = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Quit NEXUS Input Fixture", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        menu.addItem(appItem)
        let editItem = NSMenuItem()
        editItem.title = "Edit"
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        let redoItem = editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "z")
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu
        menu.addItem(editItem)
        NSApp.mainMenu = menu

        window = NSWindow(contentRect: NSRect(x: 160, y: 180, width: 700, height: 500),
                          styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.title = "NEXUS Input Fixture — synthetic data only"
        window.acceptsMouseMovedEvents = true
        window.delegate = self
        window.isReleasedWhenClosed = false
        let content = FlippedView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        window.contentView = content
        let heading = NSTextField(labelWithString: "Native click / text / drag / keyboard test")
        heading.frame = NSRect(x: 20, y: 14, width: 530, height: 24)
        heading.font = NSFont.boldSystemFont(ofSize: 16)
        content.addSubview(heading)
        resetButton = NSButton(title: "Reset fixture", target: self, action: #selector(reset(_:)))
        resetButton.frame = NSRect(x: 560, y: 10, width: 120, height: 32)
        resetButton.setAccessibilityIdentifier("fixture-reset")
        content.addSubview(resetButton)

        scrollView = NSScrollView(frame: NSRect(x: 20, y: 50, width: 660, height: 180))
        scrollView.hasVerticalScroller = true
        scrollView.borderType = .bezelBorder
        textView = NSTextView(frame: NSRect(x: 0, y: 0, width: 640, height: 180))
        textView.isRichText = false
        textView.isEditable = true
        textView.isSelectable = true
        textView.allowsUndo = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.font = NSFont.monospacedSystemFont(ofSize: 16, weight: .regular)
        textView.minSize = NSSize(width: 0, height: 180)
        textView.maxSize = NSSize(width: 640, height: CGFloat.greatestFiniteMagnitude)
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.textContainer?.containerSize = NSSize(width: 640, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.widthTracksTextView = true
        textView.delegate = self
        textView.setAccessibilityLabel("Fixture text editor")
        textView.setAccessibilityIdentifier("fixture-text")
        scrollView.documentView = textView
        content.addSubview(scrollView)

        probe = ProbeView(frame: NSRect(x: 20, y: 245, width: 660, height: 180))
        probe.setAccessibilityIdentifier("fixture-probe")
        probe.changed = { [weak self] in self?.scheduleWrite() }
        content.addSubview(probe)
        status = NSTextField(labelWithString: "Ready")
        status.frame = NSRect(x: 20, y: 435, width: 660, height: 50)
        status.maximumNumberOfLines = 3
        status.setAccessibilityIdentifier("fixture-status")
        content.addSubview(status)

        let mask: NSEvent.EventTypeMask = [.leftMouseDown, .leftMouseUp, .leftMouseDragged,
                                          .rightMouseDown, .rightMouseUp, .rightMouseDragged,
                                          .otherMouseDown, .otherMouseUp, .otherMouseDragged,
                                          .keyDown, .keyUp, .flagsChanged, .scrollWheel, .mouseMoved]
        monitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            guard let self, event.window === self.window else { return event }
            self.record(event)
            return event
        }
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(textView)
        NSApp.activate(ignoringOtherApps: true)
        writeState()
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationWillTerminate(_ notification: Notification) {
        if let monitor { NSEvent.removeMonitor(monitor) }
        writeState()
    }
    func windowDidMove(_ notification: Notification) { scheduleWrite() }
    func windowDidResize(_ notification: Notification) { scheduleWrite() }
    func textDidChange(_ notification: Notification) { textChanges += 1; scheduleWrite() }
    func textViewDidChangeSelection(_ notification: Notification) { scheduleWrite() }
    @objc private func reset(_ sender: Any?) {
        textView.string = ""
        textView.undoManager?.removeAllActions()
        textView.setSelectedRange(NSRange(location: 0, length: 0))
        probe.reset()
        events.removeAll()
        eventSequence = 0
        textChanges = 0
        resetGeneration += 1
        window.makeFirstResponder(textView)
        scheduleWrite()
    }
    private func record(_ event: NSEvent) {
        eventSequence += 1
        let point = window.convertPoint(toScreen: event.locationInWindow)
        let primaryTop = NSScreen.screens.first?.frame.maxY ?? 0
        let frame = window.frame
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let eventNames: [NSEvent.EventType: String] = [
            .leftMouseDown: "leftMouseDown", .leftMouseUp: "leftMouseUp", .leftMouseDragged: "leftMouseDragged",
            .rightMouseDown: "rightMouseDown", .rightMouseUp: "rightMouseUp", .rightMouseDragged: "rightMouseDragged",
            .otherMouseDown: "otherMouseDown", .otherMouseUp: "otherMouseUp", .otherMouseDragged: "otherMouseDragged",
            .keyDown: "keyDown", .keyUp: "keyUp", .flagsChanged: "flagsChanged", .scrollWheel: "scrollWheel",
            .mouseMoved: "mouseMoved"
        ]
        var record: [String: Any] = ["sequence": eventSequence, "type": eventNames[event.type] ?? "unknown",
            "type_raw": event.type.rawValue, "timestamp": event.timestamp,
            "modifiers_raw": flags.rawValue,
            "modifiers": ["command": flags.contains(.command), "shift": flags.contains(.shift),
                          "option": flags.contains(.option), "control": flags.contains(.control)],
            "window_point": ["x": point.x - frame.minX, "y": frame.maxY - point.y],
            "screen_point": ["x": point.x, "y": primaryTop - point.y]]
        if let systemPointer = CGEvent(source: nil)?.location {
            record["system_pointer"] = ["x": systemPointer.x, "y": systemPointer.y]
        }
        record["system_buttons"] = ["left": CGEventSource.buttonState(.combinedSessionState, button: .left),
                                    "right": CGEventSource.buttonState(.combinedSessionState, button: .right),
                                    "middle": CGEventSource.buttonState(.combinedSessionState, button: .center)]
        switch event.type {
        case .leftMouseDown, .leftMouseUp, .leftMouseDragged, .rightMouseDown, .rightMouseUp,
             .rightMouseDragged, .otherMouseDown, .otherMouseUp, .otherMouseDragged:
            record["button"] = event.buttonNumber
            record["click_count"] = event.clickCount
        case .keyDown, .keyUp:
            record["key_code"] = event.keyCode
            record["characters"] = event.characters ?? ""
            record["characters_ignoring_modifiers"] = event.charactersIgnoringModifiers ?? ""
            record["is_repeat"] = event.isARepeat
        case .flagsChanged:
            record["key_code"] = event.keyCode
        case .scrollWheel:
            record["delta_x"] = event.scrollingDeltaX
            record["delta_y"] = event.scrollingDeltaY
        default: break
        }
        events.append(record)
        if events.count > 1000 { events.removeFirst(events.count - 1000) }
        scheduleWrite()
    }
    private func scheduleWrite() {
        guard !writeScheduled else { return }
        writeScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.writeScheduled = false
            self.writeState()
        }
    }
    private func windowRect(_ view: NSView, rect: NSRect? = nil) -> NSRect {
        let screenRect = window.convertToScreen(view.convert(rect ?? view.bounds, to: nil))
        return NSRect(x: screenRect.minX - window.frame.minX, y: window.frame.maxY - screenRect.maxY,
                      width: screenRect.width, height: screenRect.height)
    }
    private func writeState() {
        guard window != nil, probe != nil, textView != nil else { return }
        status.stringValue = "Events: \(eventSequence) · text changes: \(textChanges) · drag completed: \(probe.dragCompletions)\nHandle: (\(Int(probe.handleCenter.x)), \(Int(probe.handleCenter.y))) · last button: \(probe.lastButton) · click count: \(probe.lastClickCount)"
        let primaryTop = NSScreen.screens.first?.frame.maxY ?? 0
        let range = textView.selectedRange()
        let handle = windowRect(probe, rect: probe.handleRect)
        let state: [String: Any] = ["schema_version": 1, "bundle_id": "com.nexus.workbench.input-fixture",
            "pid": ProcessInfo.processInfo.processIdentifier, "window_id": window.windowNumber,
            "reset_generation": resetGeneration, "event_sequence": eventSequence,
            "window_screen_frame": rectObject(NSRect(x: window.frame.minX, y: primaryTop - window.frame.maxY,
                                                       width: window.frame.width, height: window.frame.height)),
            "window_point_size": ["width": window.frame.width, "height": window.frame.height],
            "controls_window_points": ["text_editor": rectObject(windowRect(scrollView)),
                                       "event_probe": rectObject(windowRect(probe)),
                                       "reset": rectObject(windowRect(resetButton)), "drag_handle": rectObject(handle)],
            "text": textView.string, "selection_utf16": ["location": range.location, "length": range.length],
            "text_changes": textChanges,
            "probe": ["handle_center": ["x": probe.handleCenter.x, "y": probe.handleCenter.y],
                      "drag_started": probe.dragStarts, "drag_completed": probe.dragCompletions,
                      "drag_in_progress": probe.dragOffset != nil,
                      "last_click_count": probe.lastClickCount, "last_button": probe.lastButton],
            "events": events]
        do {
            let data = try JSONSerialization.data(withJSONObject: state, options: [.prettyPrinted, .sortedKeys])
            try FileManager.default.createDirectory(at: stateURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: stateURL, options: .atomic)
            writeError = nil
        } catch {
            writeError = error.localizedDescription
            status.stringValue = "State write failed: \(error.localizedDescription)"
            fputs("Fixture state write failed: \(error.localizedDescription)\n", stderr)
        }
    }
}

@main
private struct InputFixture {
    static func main() {
        let path = ProcessInfo.processInfo.environment["NEXUS_INPUT_FIXTURE_STATE"]
            ?? CommandLine.arguments.dropFirst().first
            ?? (NSTemporaryDirectory() + "nexus-input-fixture-state.json")
        let delegate = FixtureDelegate(stateURL: URL(fileURLWithPath: path))
        let app = NSApplication.shared
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
