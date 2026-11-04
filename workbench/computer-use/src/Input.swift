import AppKit
import ApplicationServices

// Same window-local metadata boundary observed in the official native driver.
// This exported macOS SPI is resolved explicitly and fails closed if absent;
// there is no fallback to global mouse posting or pointer warping.
enum WindowEventLocation {
    typealias Setter = @convention(c) (CGEvent, CGPoint) -> Void
    private static let library = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", RTLD_LAZY | RTLD_LOCAL)
    private static let setter: Setter? = {
        guard let library, let symbol = dlsym(library, "CGEventSetWindowLocation") else { return nil }
        return unsafeBitCast(symbol, to: Setter.self)
    }()
    static func set(_ event: CGEvent, point: CGPoint) throws {
        guard let setter else { throw HelperError(description: "macOS targeted window input is unavailable") }
        setter(event, point)
    }
}

// Track only downs already delivered. Cancellation releases the current drag
// location, never a future endpoint or keys from later text chunks.
struct HeldInputState {
    private var order: [String] = []
    private var events: [String: CGEvent] = [:]
    var releases: [CGEvent] { order.reversed().compactMap { events[$0] } }
    mutating func observe(_ event: CGEvent) throws {
        let token: String, up: CGEventType
        var down = true, flags = event.flags
        switch event.type {
        case .keyDown, .keyUp:
            token = "key:\(event.getIntegerValueField(.keyboardEventKeycode))"
            up = .keyUp; down = event.type == .keyDown
        case .flagsChanged:
            let code = event.getIntegerValueField(.keyboardEventKeycode)
            let flag: CGEventFlags
            switch code {
            case 54, 55: flag = .maskCommand
            case 56, 60: flag = .maskShift
            case 58, 61: flag = .maskAlternate
            case 59, 62: flag = .maskControl
            default: return
            }
            token = "key:\(code)"; up = .flagsChanged
            down = flags.contains(flag); flags.remove(flag)
        case .leftMouseDown, .leftMouseUp, .leftMouseDragged:
            token = "mouse:0"; up = .leftMouseUp; down = event.type != .leftMouseUp
        case .rightMouseDown, .rightMouseUp, .rightMouseDragged:
            token = "mouse:1"; up = .rightMouseUp; down = event.type != .rightMouseUp
        case .otherMouseDown, .otherMouseUp, .otherMouseDragged:
            token = "mouse:\(event.getIntegerValueField(.mouseEventButtonNumber))"
            up = .otherMouseUp; down = event.type != .otherMouseUp
        default: return
        }
        if !down { events.removeValue(forKey: token); order.removeAll { $0 == token }; return }
        guard let release = event.copy() else { throw HelperError(description: "Cannot retain input cleanup event") }
        release.type = up; release.flags = flags
        if events[token] == nil { order.append(token) }
        events[token] = release
    }
}

// Signal handling runs off the main actor because stdin can be blocked there.
// Posting and cancellation share a lock: no key-down can race after cleanup.
final class InputLifetime {
    static let shared = InputLifetime()
    private let lock = NSLock()
    private var held = HeldInputState()
    private var started = false
    private var cancelled = false
    private var targetPID: pid_t = 0
    func requireOpen(uncertain: Bool = false) throws {
        lock.lock(); defer { lock.unlock() }
        if cancelled { throw HelperError(description: "Input transport is closed", uncertain: uncertain) }
    }
    func begin(pid: pid_t) {
        lock.lock(); defer { lock.unlock() }; held = HeldInputState(); targetPID = pid; started = false
    }
    func post(_ event: CGEvent) throws {
        lock.lock(); defer { lock.unlock() }
        try require(!cancelled, "Input service is stopping")
        try require(targetPID > 0, "Input has no target process")
        try held.observe(event)
        event.timestamp = DispatchTime.now().uptimeNanoseconds
        event.postToPid(targetPID); started = true
    }
    func end() { lock.lock(); defer { lock.unlock() }; held = HeldInputState(); targetPID = 0; started = false }
    func release() {
        lock.lock(); defer { lock.unlock() }
        if started && targetPID > 0 {
            for event in held.releases { event.timestamp = DispatchTime.now().uptimeNanoseconds; event.postToPid(targetPID) }
        }
        held = HeldInputState()
        started = false
    }
    func closeTransport() {
        lock.lock(); defer { lock.unlock() }
        cancelled = true
        if started && targetPID > 0 {
            for event in held.releases { event.timestamp = DispatchTime.now().uptimeNanoseconds; event.postToPid(targetPID) }
        }
        held = HeldInputState(); started = false
    }
    func terminate() {
        lock.lock(); cancelled = true
        if started && targetPID > 0 {
            for event in held.releases { event.timestamp = DispatchTime.now().uptimeNanoseconds; event.postToPid(targetPID) }
        }
        lock.unlock()
        exit(143)
    }
}

struct InputStep {
    let event: CGEvent
    var delay: UInt64 = 8_000_000
}

struct KeyPart {
    let code: CGKeyCode
    let flag: CGEventFlags
}

struct KeyChord {
    let modifiers: [KeyPart]
    let key: CGKeyCode?
    var flags: CGEventFlags { modifiers.reduce([]) { $0.union($1.flag) } }

    static func parse(_ text: String) throws -> KeyChord {
        let tokens = text.split(separator: "+", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespaces).lowercased() }
        try require(!tokens.isEmpty && tokens.count <= 5 && tokens.allSatisfy { !$0.isEmpty }, "Invalid key chord")
        var modifiers: [KeyPart] = [], key: CGKeyCode?
        for token in tokens {
            let modifier: KeyPart?
            switch token {
            case "cmd", "command", "super", "meta", "win", "super_l", "meta_l": modifier = KeyPart(code: 55, flag: .maskCommand)
            case "super_r", "meta_r": modifier = KeyPart(code: 54, flag: .maskCommand)
            case "ctrl", "control", "control_l": modifier = KeyPart(code: 59, flag: .maskControl)
            case "control_r": modifier = KeyPart(code: 62, flag: .maskControl)
            case "alt", "option", "alt_l": modifier = KeyPart(code: 58, flag: .maskAlternate)
            case "alt_r": modifier = KeyPart(code: 61, flag: .maskAlternate)
            case "shift", "shift_l": modifier = KeyPart(code: 56, flag: .maskShift)
            case "shift_r": modifier = KeyPart(code: 60, flag: .maskShift)
            default: modifier = nil
            }
            if let modifier {
                try require(!modifiers.contains { $0.flag == modifier.flag }, "Duplicate key modifier")
                modifiers.append(modifier)
            } else {
                try require(key == nil, "Only one non-modifier key is supported per chord")
                if let code = shiftedKeyCodes[token] {
                    key = code
                    if !modifiers.contains(where: { $0.flag == .maskShift }) {
                        modifiers.append(KeyPart(code: 56, flag: .maskShift))
                    }
                } else if let code = extendedKeyCodes[token] { key = code }
                else { throw HelperError(description: "Unsupported key: \(token)") }
            }
        }
        return KeyChord(modifiers: modifiers, key: key)
    }
}

// Public macOS virtual-key codes. X keysym-style aliases match the mac client API.
let extendedKeyCodes: [String: CGKeyCode] = [
    "a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,
    "q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,
    "6":22,"5":23,"equal":24,"=":24,"9":25,"7":26,"minus":27,"-":27,"8":28,"0":29,
    "bracketright":30,"]":30,"o":31,"u":32,"bracketleft":33,"[":33,"i":34,"p":35,
    "enter":36,"return":36,"linefeed":36,"l":37,"j":38,"apostrophe":39,"'":39,"k":40,
    "semicolon":41,";":41,"backslash":42,"\\":42,"comma":43,",":43,"slash":44,"/":44,
    "n":45,"m":46,"period":47,".":47,"tab":48,"space":49,"grave":50,"`":50,
    "backspace":51,"back_space":51,"escape":53,"esc":53,
    "kp_decimal":65,"kp_multiply":67,"kp_add":69,"kp_divide":75,"kp_enter":76,
    "kp_subtract":78,"kp_equal":81,"kp_0":82,"kp_1":83,"kp_2":84,"kp_3":85,
    "kp_4":86,"kp_5":87,"kp_6":88,"kp_7":89,"kp_8":91,"kp_9":92,
    "f5":96,"f6":97,"f7":98,"f3":99,"f8":100,"f9":101,"f11":103,"f13":105,
    "f16":106,"f14":107,"f10":109,"f12":111,"f15":113,"help":114,"home":115,
    "f17":64,"f18":79,"f19":80,"f20":90,
    "pageup":116,"page_up":116,"prior":116,"delete":117,"forwarddelete":117,"end":119,
    "f4":118,"f2":120,"pagedown":121,"page_down":121,"next":121,"f1":122,
    "left":123,"arrowleft":123,"right":124,"arrowright":124,
    "down":125,"arrowdown":125,"up":126,"arrowup":126
]

let shiftedKeyCodes: [String: CGKeyCode] = [
    "exclam":18,"!":18,"at":19,"@":19,"numbersign":20,"#":20,"dollar":21,"$":21,
    "percent":23,"%":23,"asciicircum":22,"^":22,"ampersand":26,"&":26,
    "asterisk":28,"*":28,"parenleft":25,"(":25,"parenright":29,")":29,
    "underscore":27,"_":27,"plus":24,"braceleft":33,"{":33,"braceright":30,"}":30,
    "bar":42,"|":42,"colon":41,":":41,"quotedbl":39,"\"":39,
    "less":43,"<":43,"greater":47,">":47,"question":44,"?":44,"asciitilde":50,"~":50
]

func milliseconds(_ input: [String: Any], default value: Double = 0, minimum: Double = 0) throws -> UInt64 {
    let duration = input["duration_ms"] == nil ? value : try number(input, "duration_ms")
    try require(duration >= minimum && duration <= 2000 && duration.rounded() == duration, "Invalid duration_ms")
    return UInt64(duration) * 1_000_000
}

func endpoint(_ input: [String: Any], _ name: String, _ frame: CGRect) throws -> CGPoint {
    guard let pair = input[name] as? [Any], pair.count == 2 else { throw HelperError(description: "Invalid \(name) point") }
    return try localPoint(["x": pair[0], "y": pair[1]], frame)
}

struct InputPlan {
    var steps: [InputStep] = []
    // Releases are retained separately so cancellation/focus loss never leaves a held button/key.
    var releases: [CGEvent] = []
    let source: CGEventSource
    init() throws {
        guard let source = CGEventSource(stateID: .privateState) else {
            throw HelperError(description: "Cannot create private input event source")
        }
        self.source = source
    }

    mutating func bind(windowID: CGWindowID, frame: CGRect) throws {
        func bound(_ original: CGEvent) throws -> CGEvent {
            let pointerTypes: Set<CGEventType> = [.mouseMoved, .leftMouseDown, .leftMouseUp,
                .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp,
                .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .scrollWheel]
            if pointerTypes.contains(original.type) {
                // NSEvent supplies the native windowNumber metadata (separate
                // from the public window-under-pointer fields). CGEvent's bare
                // mouse constructor does not retain this target window number.
                let type = original.type == .scrollWheel ? NSEvent.EventType.mouseMoved
                    : NSEvent.EventType(rawValue: UInt(original.type.rawValue))!
                guard let event = NSEvent.mouseEvent(with: type, location: original.location,
                    modifierFlags: [], timestamp: 0, windowNumber: Int(windowID), context: nil,
                    eventNumber: Int(original.getIntegerValueField(.mouseEventNumber)),
                    clickCount: Int(original.getIntegerValueField(.mouseEventClickState)), pressure: 1)?.cgEvent else {
                    throw HelperError(description: "Cannot construct targeted window mouse event")
                }
                event.setSource(source)
                event.type = original.type
                event.flags = original.flags
                event.location = original.location
                event.setIntegerValueField(.mouseEventButtonNumber, value: original.getIntegerValueField(.mouseEventButtonNumber))
                if original.type == .scrollWheel {
                    for field: CGEventField in [.scrollWheelEventDeltaAxis1, .scrollWheelEventDeltaAxis2, .scrollWheelEventDeltaAxis3,
                        .scrollWheelEventFixedPtDeltaAxis1, .scrollWheelEventFixedPtDeltaAxis2, .scrollWheelEventFixedPtDeltaAxis3,
                        .scrollWheelEventPointDeltaAxis1, .scrollWheelEventPointDeltaAxis2, .scrollWheelEventPointDeltaAxis3,
                        .scrollWheelEventIsContinuous] {
                        event.setIntegerValueField(field, value: original.getIntegerValueField(field))
                    }
                }
                event.setIntegerValueField(.mouseEventWindowUnderMousePointer, value: Int64(windowID))
                event.setIntegerValueField(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent, value: Int64(windowID))
                event.setIntegerValueField(.mouseEventSubtype, value: 3)
                try WindowEventLocation.set(event, point: CGPoint(x: event.location.x - frame.minX,
                    y: event.location.y - frame.minY))
                let mouseMetadata = original.type == .scrollWheel ||
                    (event.getIntegerValueField(.mouseEventWindowUnderMousePointer) == Int64(windowID)
                    && event.getIntegerValueField(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent) == Int64(windowID)
                    && event.getIntegerValueField(.mouseEventSubtype) == 3)
                try require(mouseMetadata && NSEvent(cgEvent: event)?.windowNumber == Int(windowID),
                    "macOS did not retain targeted window input metadata")
                return event
            }
            return original
        }
        for index in steps.indices { steps[index] = InputStep(event: try bound(steps[index].event), delay: steps[index].delay) }
        releases = try releases.map(bound)
    }

    mutating func add(_ event: CGEvent?, flags: CGEventFlags = [], delay: UInt64 = 8_000_000) throws {
        guard let event else { throw HelperError(description: "Unable to construct input event") }
        event.flags = flags
        steps.append(InputStep(event: event, delay: delay))
    }
    func keyEvent(_ code: CGKeyCode, down: Bool, flags: CGEventFlags, modifier: Bool = false) throws -> CGEvent {
        guard let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down) else {
            throw HelperError(description: "Unable to construct key event")
        }
        event.flags = flags
        if modifier { event.type = .flagsChanged }
        return event
    }
    mutating func hold(_ chord: KeyChord) throws {
        var flags: CGEventFlags = []
        for modifier in chord.modifiers {
            flags.insert(modifier.flag)
            try add(keyEvent(modifier.code, down: true, flags: flags, modifier: true), flags: flags)
            var releaseFlags = flags; releaseFlags.remove(modifier.flag)
            releases.insert(try keyEvent(modifier.code, down: false, flags: releaseFlags, modifier: true), at: 0)
        }
        if let key = chord.key {
            try add(keyEvent(key, down: true, flags: flags), flags: flags)
            releases.insert(try keyEvent(key, down: false, flags: flags), at: 0)
        }
    }
    mutating func finish(includeMouse: Bool = true) {
        steps.append(contentsOf: releases.filter {
            includeMouse || ![CGEventType.leftMouseUp, .rightMouseUp, .otherMouseUp].contains($0.type)
        }.map { InputStep(event: $0) })
    }
}

func inputPlan(_ input: [String: Any], name: String, frame: CGRect) throws -> InputPlan {
    var plan = try InputPlan()
    let chord = try (input["key"] as? String).map(KeyChord.parse) ?? KeyChord(modifiers: [], key: nil)
    switch name {
    case "click":
        let point = try localPoint(input, frame)
        let buttonName = (input["mouse_button"] as? String) ?? "left"
        let button: CGMouseButton, down: CGEventType, up: CGEventType
        switch buttonName {
        case "left": button = .left; down = .leftMouseDown; up = .leftMouseUp
        case "right": button = .right; down = .rightMouseDown; up = .rightMouseUp
        case "middle": button = .center; down = .otherMouseDown; up = .otherMouseUp
        default: throw HelperError(description: "Invalid mouse_button")
        }
        let count = input["click_count"] == nil ? 1 : try number(input, "click_count")
        try require(count >= 1 && count <= 3 && count.rounded() == count, "Invalid click_count")
        let duration = try milliseconds(input)
        try plan.hold(chord)
        try plan.add(CGEvent(mouseEventSource: plan.source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: button), flags: chord.flags)
        for index in 1...Int(count) {
            guard let press = CGEvent(mouseEventSource: plan.source, mouseType: down, mouseCursorPosition: point, mouseButton: button),
                  let release = CGEvent(mouseEventSource: plan.source, mouseType: up, mouseCursorPosition: point, mouseButton: button) else {
                throw HelperError(description: "Unable to construct mouse event")
            }
            press.setIntegerValueField(.mouseEventClickState, value: Int64(index))
            release.setIntegerValueField(.mouseEventClickState, value: Int64(index))
            release.flags = chord.flags
            plan.releases.insert(release, at: 0)
            try plan.add(press, flags: chord.flags, delay: max(8_000_000, duration))
            try plan.add(release, flags: chord.flags, delay: 60_000_000)
        }
        plan.finish(includeMouse: false)
    case "drag":
        let from = try endpoint(input, "from", frame), to = try endpoint(input, "to", frame)
        let duration = try milliseconds(input, default: 500, minimum: 100)
        try plan.hold(chord)
        try plan.add(CGEvent(mouseEventSource: plan.source, mouseType: .mouseMoved, mouseCursorPosition: from, mouseButton: .left), flags: chord.flags)
        try plan.add(CGEvent(mouseEventSource: plan.source, mouseType: .leftMouseDown, mouseCursorPosition: from, mouseButton: .left), flags: chord.flags, delay: 30_000_000)
        guard let release = CGEvent(mouseEventSource: plan.source, mouseType: .leftMouseUp, mouseCursorPosition: to, mouseButton: .left) else {
            throw HelperError(description: "Unable to construct drag release")
        }
        release.flags = chord.flags
        plan.releases.insert(release, at: 0)
        let count = max(10, Int(duration / 16_000_000))
        for step in 1...count {
            let t = Double(step) / Double(count), eased = t * t * (3 - 2 * t)
            let point = CGPoint(x: from.x + (to.x - from.x) * eased, y: from.y + (to.y - from.y) * eased)
            try plan.add(CGEvent(mouseEventSource: plan.source, mouseType: .leftMouseDragged, mouseCursorPosition: point, mouseButton: .left), flags: chord.flags, delay: duration / UInt64(count))
        }
        plan.finish()
    case "key":
        try require(input["key"] is String, "Missing key")
        try plan.hold(chord)
        if !plan.steps.isEmpty { plan.steps[plan.steps.count - 1].delay = max(8_000_000, try milliseconds(input)) }
        plan.finish()
    case "type":
        let text = try string(input, "text")
        try require(text.utf16.count <= 2000 && !text.unicodeScalars.contains {
            CharacterSet.controlCharacters.contains($0) && $0 != "\n" && $0 != "\r" && $0 != "\t"
        }, "Text must contain 1–2000 UTF-16 units; only newline and tab control characters are supported")
        var chunk: [UniChar] = []
        func flush(_ units: [UniChar], _ plan: inout InputPlan) throws {
            if units.isEmpty { return }
            for down in [true, false] {
                let event = try plan.keyEvent(0, down: down, flags: [])
                units.withUnsafeBufferPointer { event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: $0.baseAddress!) }
                try plan.add(event, delay: 2_000_000)
            }
        }
        for scalar in text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n").unicodeScalars {
            if scalar == "\n" || scalar == "\t" {
                try flush(chunk, &plan); chunk = []
                let code: CGKeyCode = scalar == "\n" ? 36 : 48
                try plan.add(plan.keyEvent(code, down: true, flags: []), delay: 2_000_000)
                try plan.add(plan.keyEvent(code, down: false, flags: []), delay: 2_000_000)
            } else {
                let units = Array(String(scalar).utf16)
                if chunk.count + units.count > 20 { try flush(chunk, &plan); chunk = [] }
                chunk.append(contentsOf: units)
            }
        }
        try flush(chunk, &plan)
    case "scroll":
        let delta = try number(input, "delta_y"), point = try localPoint(input, frame)
        try require(abs(delta) <= 2000 && delta.rounded() == delta && delta != 0, "Invalid delta_y")
        try plan.add(CGEvent(mouseEventSource: plan.source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left))
        try plan.add(CGEvent(scrollWheelEvent2Source: plan.source, units: .pixel, wheelCount: 1, wheel1: Int32(-delta), wheel2: 0, wheel3: 0))
        plan.steps.last?.event.location = point
    default: throw HelperError(description: "Unsupported action")
    }
    return plan
}
