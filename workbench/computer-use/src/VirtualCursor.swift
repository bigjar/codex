import AppKit
import ApplicationServices

// An independent visual cursor. It cannot become key or receive mouse events,
// and it never calls NSCursor.hide, CGWarpMouseCursorPosition or global posting.
@MainActor
final class VirtualCursor {
    private final class Panel: NSPanel {
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
    }
    private final class CursorView: NSView {
        var pressed = false
        override func draw(_ dirtyRect: NSRect) {
            let arrow = NSBezierPath()
            arrow.move(to: NSPoint(x: 3, y: 35))
            arrow.line(to: NSPoint(x: 3, y: 10))
            arrow.line(to: NSPoint(x: 10, y: 16))
            arrow.line(to: NSPoint(x: 16, y: 4))
            arrow.line(to: NSPoint(x: 22, y: 7))
            arrow.line(to: NSPoint(x: 16, y: 20))
            arrow.line(to: NSPoint(x: 25, y: 20))
            arrow.close()
            (pressed ? NSColor.systemOrange : NSColor.systemBlue).setFill()
            arrow.fill()
            NSColor.white.setStroke(); arrow.lineWidth = 2; arrow.stroke()
        }
    }
    private var panel: Panel?
    private var view: CursorView?
    func update(_ event: CGEvent, windowID: CGWindowID) {
        let pointerTypes: Set<CGEventType> = [.mouseMoved, .leftMouseDown, .leftMouseUp,
            .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp,
            .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .scrollWheel]
        guard pointerTypes.contains(event.type) else { return }
        if panel == nil {
            _ = NSApplication.shared
            let window = Panel(contentRect: CGRect(x: 0, y: 0, width: 30, height: 40),
                               styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            window.isOpaque = false; window.backgroundColor = .clear
            window.hasShadow = false; window.ignoresMouseEvents = true
            window.hidesOnDeactivate = false; window.isReleasedWhenClosed = false
            window.level = .normal
            window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .transient]
            window.title = "NEXUS Virtual Cursor"
            window.setAccessibilityElement(false)
            let content = CursorView(frame: CGRect(x: 0, y: 0, width: 30, height: 40))
            content.setAccessibilityElement(false)
            window.contentView = content
            panel = window; view = content
        }
        // CGEvent is top-left based; AppKit is bottom-left based. The primary
        // screen defines the global origin even for negative secondary displays.
        let primaryHeight = CGDisplayBounds(CGMainDisplayID()).height
        let point = event.location
        panel?.setFrameOrigin(CGPoint(x: point.x - 3, y: primaryHeight - point.y - 35))
        if [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type) { view?.pressed = true }
        if [.leftMouseUp, .rightMouseUp, .otherMouseUp].contains(event.type) { view?.pressed = false }
        view?.needsDisplay = true
        panel?.order(.above, relativeTo: Int(windowID))
        panel?.displayIfNeeded()
    }
    func hide() { panel?.orderOut(nil); view?.pressed = false }
}
