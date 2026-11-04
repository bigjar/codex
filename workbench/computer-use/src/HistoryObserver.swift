import AppKit
import ApplicationServices
import CryptoKit

// Opt-in AX text history is a separate process mode. This module never requests
// permissions, captures pixels/audio, posts events or reads keyboard counters.
private let historyNodeLimit = 1000
private let historyDepthLimit = 32
private let historyTextLimit = 12_000
private let historyTitleLimit = 512

private func historyClean(_ value: String, bytes: Int) -> String {
    var result = "", count = 0
    for scalar in value.unicodeScalars {
        if CharacterSet.controlCharacters.contains(scalar) && scalar != "\n" && scalar != "\t" { continue }
        let size = String(scalar).utf8.count
        if count + size > bytes { break }
        result.unicodeScalars.append(scalar); count += size
    }
    return result
}
private func historyBundleID(_ value: String) -> Bool {
    !value.isEmpty && value.utf8.count <= 200 && !value.hasPrefix("com.nexus.workbench")
        && value.utf8.allSatisfy { (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || [45, 46, 95].contains($0) }
}
private func historyHost(_ value: String) -> String? {
    let host = value.lowercased()
    guard host == value, !host.isEmpty, host.utf8.count <= 253,
          host.split(separator: ".", omittingEmptySubsequences: false).allSatisfy({ label in
              !label.isEmpty && label.utf8.count <= 63 && label.first != "-" && label.last != "-"
                  && label.utf8.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 }
          }) else { return nil }
    let parts = host.split(separator: ".")
    if host.utf8.allSatisfy({ (48...57).contains($0) || $0 == 46 }) {
        guard parts.count == 4 && parts.allSatisfy({ part in
            guard let value = UInt8(part) else { return false }; return String(value) == part
        }) else { return nil }
    }
    if parts.contains(where: { $0.hasPrefix("0x") && $0.dropFirst(2).allSatisfy({ $0.isHexDigit }) }) { return nil }
    return host
}
private func historyKnownBrowser(_ id: String) -> Bool {
    ["com.apple.Safari", "com.google.Chrome", "com.google.Chrome.beta", "com.microsoft.edgemac", "com.brave.Browser",
     "org.mozilla.firefox", "company.thebrowser.Browser", "com.vivaldi.Vivaldi"].contains(id)
}
private func historyURLString(_ value: Any?) -> String? {
    if let url = value as? URL { return url.absoluteString }
    return value as? String
}
private struct HistoryApplicationPolicy {
    let id: String
    let name: String
    let browser: Bool
    let hosts: Set<String>
}
private enum HistoryCommand {
    case status, start([HistoryApplicationPolicy]), poll, stop
    static func parse(_ input: [String: Any]) throws -> HistoryCommand {
        let action = try string(input, "action")
        try require(input.keys.allSatisfy { action == "history_start" ? ["action", "applications"].contains($0) : $0 == "action" }, "Unknown history action parameter")
        switch action {
        case "history_status": return .status
        case "history_poll": return .poll
        case "history_stop": return .stop
        case "history_start":
            guard let applications = input["applications"] as? [[String: Any]] else { throw HelperError(description: "History applications must be an array") }
            try require(!applications.isEmpty && applications.count <= 32, "History requires 1–32 applications")
            var result: [HistoryApplicationPolicy] = [], ids = Set<String>(), totalHosts = 0
            for item in applications {
                try require(item.keys.allSatisfy { ["app_id", "name", "browser", "hosts"].contains($0) }, "Unknown history application parameter")
                let id = try string(item, "app_id"), name = try string(item, "name")
                try require(historyBundleID(id) && ids.insert(id).inserted && name.utf8.count <= 512, "Invalid or duplicate history application")
                guard let flag = item["browser"] as? NSNumber, CFGetTypeID(flag) == CFBooleanGetTypeID(),
                      let hosts = item["hosts"] as? [String] else { throw HelperError(description: "History browser/hosts are required") }
                try require(hosts.count <= 32, "History permits at most 32 hosts per application")
                var exact = Set<String>()
                for host in hosts {
                    guard let normalized = historyHost(host) else { throw HelperError(description: "History hosts must be exact lowercase hostnames") }
                    try require(exact.insert(normalized).inserted, "Duplicate history host")
                }
                totalHosts += hosts.count
                try require(totalHosts <= 128, "History permits at most 128 hosts")
                result.append(HistoryApplicationPolicy(id: id, name: historyClean(name, bytes: 512), browser: flag.boolValue || historyKnownBrowser(id), hosts: exact))
            }
            return .start(result)
        default: throw HelperError(description: "Unsupported history-only action")
        }
    }
}
private struct HistoryURL: Equatable {
    let original: String
    let sanitized: String
    static func allowed(_ value: String?, hosts: Set<String>) -> HistoryURL? {
        guard let value, value.utf8.count <= 2048,
              !value.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }),
              var parsed = URLComponents(string: value), ["http", "https"].contains(parsed.scheme?.lowercased() ?? ""),
              parsed.user == nil, parsed.password == nil, let rawHost = parsed.host?.lowercased(),
              let host = historyHost(rawHost.hasSuffix(".") ? String(rawHost.dropLast()) : rawHost), hosts.contains(host),
              historyHost(host) != nil, parsed.url != nil else { return nil }
        parsed.query = nil; parsed.fragment = nil
        guard let sanitized = parsed.url?.absoluteString else { return nil }
        return HistoryURL(original: value, sanitized: sanitized)
    }
}
private struct HistoryBudget {
    var count = 0
    var exhausted = false
    mutating func enter(_ depth: Int) -> Bool {
        if depth > historyDepthLimit || count >= historyNodeLimit { exhausted = true; return false }
        count += 1; return true
    }
}
private struct HistoryMetadata {
    let role: String
    let subrole: String
    let editable: Bool
    let documentURL: String?
    var blocked: Bool {
        role.isEmpty || editable || ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField", "AXSecureTextField"].contains(role)
            || subrole.hasPrefix("AXSecure") || subrole == "AXSearchTextField"
    }
    var webDocument: Bool {
        ["AXWebArea", "AXHTMLArea", "AXFrame", "AXIFrame", "AXWebFrame"].contains(role)
            || ["AXFrame", "AXIFrame", "AXWebFrame"].contains(subrole) || documentURL.map { value in
            guard let scheme = URLComponents(string: value)?.scheme?.lowercased() else { return false }
            return scheme == "http" || scheme == "https"
        } == true
    }
}
private protocol HistoryReader {
    associatedtype Node
    func metadata(_ node: Node) -> HistoryMetadata
    func children(_ node: Node) -> [Node]
    func url(_ node: Node) -> String?
    func text(_ node: Node, _ field: String) -> String?
    func same(_ left: Node, _ right: Node) -> Bool
}
private struct HistoryAreas<Node> {
    var nodes: [Node] = []
    var webContext = false
}
private func historyAreas<R: HistoryReader>(_ reader: R, root: R.Node, budget: inout HistoryBudget) -> HistoryAreas<R.Node> {
    var result = HistoryAreas<R.Node>()
    func visit(_ node: R.Node, _ depth: Int) {
        guard budget.enter(depth) else { return }
        let meta = reader.metadata(node)
        if meta.blocked { return }
        if meta.webDocument { result.webContext = true }
        if meta.role == "AXWebArea" { result.nodes.append(node); return }
        for child in reader.children(node).prefix(historyNodeLimit) { visit(child, depth + 1); if budget.exhausted { return } }
    }
    visit(root, 0); return result
}
private struct HistoryCandidate<Node> {
    let root: Node
    let browser: Bool
    let url: HistoryURL?
    var text = ""
    var title = ""
}
private func historyVerifyDocument<R: HistoryReader>(_ reader: R, window: R.Node,
    candidate: HistoryCandidate<R.Node>, policy: HistoryApplicationPolicy, budget: inout HistoryBudget) -> Bool {
    let current = historyAreas(reader, root: window, budget: &budget)
    guard !budget.exhausted else { return false }
    if candidate.browser {
        guard current.nodes.count == 1, reader.same(candidate.root, current.nodes[0]),
              let url = HistoryURL.allowed(reader.url(current.nodes[0]), hosts: policy.hosts), url == candidate.url else { return false }
    } else if current.webContext { return false }
    return true
}
private func historySample<R: HistoryReader>(_ reader: R, root: R.Node, policy: HistoryApplicationPolicy,
    verify: (HistoryCandidate<R.Node>, inout HistoryBudget) -> Bool) -> HistoryCandidate<R.Node>? {
    var budget = HistoryBudget()
    let areas = historyAreas(reader, root: root, budget: &budget)
    guard !budget.exhausted else { return nil }
    let browser = policy.browser || areas.webContext
    let selected: R.Node, page: HistoryURL?
    if browser {
        // An unknown embedded browser must be explicitly marked and allowed;
        // absence of a browser flag never falls back to ordinary window text.
        guard policy.browser, areas.nodes.count == 1,
              let allowed = HistoryURL.allowed(reader.url(areas.nodes[0]), hosts: policy.hosts) else { return nil }
        selected = areas.nodes[0]; page = allowed
    } else { selected = root; page = nil }
    var candidate = HistoryCandidate(root: selected, browser: browser, url: page)
    guard verify(candidate, &budget), !budget.exhausted else { return nil }
    var seen = Set<String>(), bytes = 0, invalidated = false, clipped = false
    func visit(_ node: R.Node, _ depth: Int) {
        guard !invalidated else { return }
        if bytes >= historyTextLimit { clipped = true; return }
        guard budget.enter(depth) else { return }
        let meta = reader.metadata(node)
        if meta.blocked { return }
        // Only the selected main document is collected. Frames and nested web
        // documents are skipped, including same-origin frames and unknown URLs.
        if depth > 0 && meta.webDocument { return }
        for field in ["AXTitle", "AXDescription", "AXValue"] {
            if bytes >= historyTextLimit { break }
            if reader.metadata(node).blocked { invalidated = true; return }
            let raw = reader.text(node, field)
            if reader.metadata(node).blocked { invalidated = true; return }
            guard let raw else { continue }
            if raw.utf8.count > historyTextLimit - bytes { clipped = true }
            if depth == 0 && field == "AXTitle" { candidate.title = historyClean(raw, bytes: historyTitleLimit) }
            let value = historyClean(raw, bytes: historyTextLimit - bytes).trimmingCharacters(in: .whitespacesAndNewlines)
            if !value.isEmpty && seen.insert(value).inserted {
                let separator = candidate.text.isEmpty ? "" : "\n"
                let bounded = historyClean(separator + value, bytes: historyTextLimit - bytes)
                candidate.text += bounded; bytes += bounded.utf8.count
            }
        }
        for child in reader.children(node).prefix(historyNodeLimit) { visit(child, depth + 1); if budget.exhausted { return } }
    }
    visit(selected, 0)
    if clipped {
        let suffix = "\n[AX内容已截断]"
        candidate.text = historyClean(candidate.text, bytes: historyTextLimit - suffix.utf8.count) + suffix
    }
    guard !invalidated, !budget.exhausted, !candidate.text.isEmpty || !candidate.title.isEmpty,
          verify(candidate, &budget), !budget.exhausted else { return nil }
    return candidate
}
private struct HistoryAXReader: HistoryReader {
    func metadata(_ node: AXUIElement) -> HistoryMetadata {
        let role = attribute(node, kAXRoleAttribute) as? String ?? ""
        let subrole = attribute(node, kAXSubroleAttribute) as? String ?? ""
        // Do not ask editable/secure controls for any textual attribute.
        if ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField", "AXSecureTextField"].contains(role) || subrole.hasPrefix("AXSecure") || subrole == "AXSearchTextField" {
            return HistoryMetadata(role: role, subrole: subrole, editable: true, documentURL: nil)
        }
        var editable: DarwinBoolean = false
        let result = AXUIElementIsAttributeSettable(node, kAXValueAttribute as CFString, &editable)
        let blocked = editable.boolValue || ![AXError.success, .attributeUnsupported].contains(result)
        let names = ["AXWindow", "AXWebArea", "AXHTMLArea"].contains(role) ? [kAXDocumentAttribute, "AXDocumentURL", "AXURL"] : [kAXDocumentAttribute, "AXDocumentURL"]
        let urls = blocked ? [] : names.compactMap { historyURLString(attribute(node, $0)) }
        let document = urls.first { ["http", "https"].contains(URLComponents(string: $0)?.scheme?.lowercased() ?? "") } ?? urls.first
        return HistoryMetadata(role: role, subrole: subrole, editable: blocked, documentURL: document)
    }
    func children(_ node: AXUIElement) -> [AXUIElement] { attribute(node, kAXChildrenAttribute) as? [AXUIElement] ?? [] }
    func url(_ node: AXUIElement) -> String? {
        historyURLString(attribute(node, "AXURL"))
    }
    func text(_ node: AXUIElement, _ field: String) -> String? { attribute(node, field) as? String }
    func same(_ left: AXUIElement, _ right: AXUIElement) -> Bool { CFEqual(left, right) }
}
private struct HistorySession {
    var running = false
    var policies: [String: HistoryApplicationPolicy] = [:]
    var pending: String?
    var fingerprint: String?
    mutating func start(_ values: [HistoryApplicationPolicy]) {
        policies = Dictionary(uniqueKeysWithValues: values.map { ($0.id, $0) }); running = true; pending = "initial"; fingerprint = nil
    }
    mutating func stop() { running = false; policies.removeAll(); pending = nil; fingerprint = nil }
}
private func historyAXEvent(_ observer: AXObserver, _ element: AXUIElement, _ notification: CFString, _ context: UnsafeMutableRawPointer?) {
    guard let context else { return }
    let collector = Unmanaged<HistoryObserver>.fromOpaque(context).takeUnretainedValue()
    Task { @MainActor [weak collector] in collector?.noticed(notification as String) }
}
@MainActor private final class HistoryObserver {
    private var state = HistorySession()
    private var activation: NSObjectProtocol?
    private var observer: AXObserver?
    private var appElement: AXUIElement?
    private var windowElement: AXUIElement?
    private var pid: pid_t?
    private let applicationNotifications = ["AXFocusedWindowChanged", "AXFocusedUIElementChanged", "AXWindowCreated"]
    private let windowNotifications = ["AXTitleChanged", "AXMoved", "AXResized", "AXLayoutChanged", "AXSelectedChildrenChanged"]
    private func application() -> NSRunningApplication? {
        guard let app = NSWorkspace.shared.frontmostApplication, app.activationPolicy == .regular,
              let id = app.bundleIdentifier, historyBundleID(id), state.policies[id] != nil else { return nil }
        return app
    }
    private func focus(_ app: AXUIElement) -> AXUIElement? {
        guard let value = attribute(app, kAXFocusedWindowAttribute), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }
    private func removeObserver() {
        if let observer {
            if let appElement { for name in applicationNotifications { AXObserverRemoveNotification(observer, appElement, name as CFString) } }
            if let windowElement { for name in windowNotifications { AXObserverRemoveNotification(observer, windowElement, name as CFString) } }
            CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
        }
        observer = nil; appElement = nil; windowElement = nil; pid = nil
    }
    private func bindWindow() {
        guard let observer, let appElement else { return }
        let next = focus(appElement)
        if let next, let previous = windowElement, CFEqual(next, previous) { return }
        if let windowElement { for name in windowNotifications { AXObserverRemoveNotification(observer, windowElement, name as CFString) } }
        windowElement = next
        if let next { for name in windowNotifications { AXObserverAddNotification(observer, next, name as CFString, Unmanaged.passUnretained(self).toOpaque()) } }
    }
    private func rebind() {
        guard let app = application() else { removeObserver(); return }
        if pid == app.processIdentifier { bindWindow(); return }
        removeObserver(); pid = app.processIdentifier
        let element = AXUIElementCreateApplication(app.processIdentifier); appElement = element
        var created: AXObserver?
        if AXObserverCreate(app.processIdentifier, historyAXEvent, &created) == .success, let created {
            observer = created
            for name in applicationNotifications { AXObserverAddNotification(created, element, name as CFString, Unmanaged.passUnretained(self).toOpaque()) }
            CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(created), .commonModes)
            bindWindow()
        }
    }
    func noticed(_ name: String) {
        guard state.running else { return }
        let trigger = name == "AXFocusedUIElementChanged" ? "focus" : name == "AXTitleChanged" ? "title" : ["AXFocusedWindowChanged", "AXWindowCreated"].contains(name) ? "window" : "layout"
        if state.pending != "initial" && state.pending != "application" { state.pending = trigger }
        rebind()
    }
    func stop() { removeObserver(); if let activation { NSWorkspace.shared.notificationCenter.removeObserver(activation) }; activation = nil; state.stop() }
    private func status() -> [String: Any] {
        let apps = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular && $0.bundleIdentifier.map(historyBundleID) == true }.map { app -> [String: Any] in
            let id = app.bundleIdentifier ?? ""
            return ["app_id": id, "name": historyClean(app.localizedName ?? id, bytes: 512), "browser": historyKnownBrowser(id)]
        }.sorted { ($0["app_id"] as? String ?? "") < ($1["app_id"] as? String ?? "") }
        return ["history_protocol": 1, "mode": "history-only", "accessibility": AXIsProcessTrusted(), "running": state.running, "apps": apps]
    }
    private func poll() -> [String: Any] {
        let trusted = AXIsProcessTrusted()
        var observations: [[String: Any]] = []
        if !trusted { stop() }
        if trusted && state.running {
            rebind()
            if let app = application(), let id = app.bundleIdentifier, let policy = state.policies[id] {
                let selectedPID = app.processIdentifier, element = AXUIElementCreateApplication(selectedPID)
                if let window = focus(element) {
                    let reader = HistoryAXReader()
                    let candidate = historySample(reader, root: window, policy: policy) { candidate, budget in
                        guard let active = self.application(), active.processIdentifier == selectedPID, active.bundleIdentifier == id,
                              let currentWindow = self.focus(element), CFEqual(window, currentWindow) else { return false }
                        guard historyVerifyDocument(reader, window: currentWindow, candidate: candidate, policy: policy, budget: &budget) else { return false }
                        guard self.application()?.processIdentifier == selectedPID,
                              let afterWindow = self.focus(element), CFEqual(window, afterWindow) else { return false }
                        return true
                    }
                    if let candidate {
                        let identity = [id, String(selectedPID), String(CFHash(window)), candidate.url?.sanitized ?? "", candidate.title, candidate.text].joined(separator: "\u{1f}")
                        let fingerprint = SHA256.hash(data: Data(identity.utf8)).map { String(format: "%02x", $0) }.joined()
                        if state.fingerprint != fingerprint {
                            var value: [String: Any] = ["app_id": id, "name": historyClean(app.localizedName ?? policy.name, bytes: 512), "trigger": state.pending ?? "poll_changed", "observed_at": ISO8601DateFormatter().string(from: Date()), "text": candidate.text, "title": candidate.title, "is_browser": candidate.browser]
                            if let url = candidate.url { value["url"] = url.sanitized }
                            observations.append(value); state.fingerprint = fingerprint
                        }
                    }
                }
            }
            state.pending = nil
        }
        return ["history_protocol": 1, "mode": "history-only", "accessibility": trusted, "running": state.running, "observations": observations]
    }
    func execute(_ input: [String: Any]) throws -> [String: Any] {
        switch try HistoryCommand.parse(input) {
        case .status: return status()
        case .poll: return poll()
        case .stop: stop(); return ["history_protocol": 1, "mode": "history-only", "running": false]
        case .start(let policies):
            // Permission is checked without prompting; no AX text is read here.
            try require(AXIsProcessTrusted(), "History requires existing Accessibility permission; permission is never requested")
            stop(); state.start(policies)
            activation = NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in guard let self, self.state.running else { return }; if self.state.pending != "initial" { self.state.pending = "application" }; self.rebind() }
            }
            rebind()
            return ["history_protocol": 1, "mode": "history-only", "accessibility": true, "running": true, "applications": policies.count]
        }
    }
}
@MainActor func runHistoryOnly() async {
    let observer = HistoryObserver()
    signal(SIGTERM, SIG_IGN)
    let termination = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
    termination.setEventHandler { observer.stop(); exit(0) }; termination.resume()
    defer { observer.stop(); termination.cancel() }
    let lines = AsyncStream<String> { continuation in DispatchQueue.global(qos: .userInitiated).async { while let line = readLine() { continuation.yield(line) }; continuation.finish() } }
    for await line in lines {
        var response: [String: Any]
        do {
            try require(line.utf8.count <= 48_000, "History request exceeds 48 KB")
            guard let input = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any] else { throw HelperError(description: "History request must be an object") }
            response = ["ok": true, "result": try observer.execute(input)]
        } catch let error as HelperError { response = ["ok": false, "error": error.description, "uncertain": false] }
        catch { response = ["ok": false, "error": String(describing: error), "uncertain": false] }
        if let data = try? JSONSerialization.data(withJSONObject: response, options: [.sortedKeys]), let text = String(data: data, encoding: .utf8) { print(text); fflush(stdout) }
    }
}

// Pure fixtures deliberately do not instantiate HistoryObserver, NSWorkspace,
// AXUIElement, NSApplication, permission checks or a real history process.
@MainActor func runHistorySelfTest() throws {
    final class Node {
        let id: String
        var meta: HistoryMetadata
        var fields: [String: String]
        var address: String?
        var children: [Node]
        init(_ id: String, role: String = "AXStaticText", subrole: String = "", editable: Bool = false, document: String? = nil, url: String? = nil, text: String = "", children: [Node] = []) {
            self.id = id; meta = HistoryMetadata(role: role, subrole: subrole, editable: editable, documentURL: document); fields = ["AXValue": text, "AXTitle": id]; address = url; self.children = children
        }
    }
    final class Reader: HistoryReader {
        var reads: [String] = []
        var onRead: ((Node, String) -> Void)?
        func metadata(_ node: Node) -> HistoryMetadata { node.meta }
        func children(_ node: Node) -> [Node] { node.children }
        func url(_ node: Node) -> String? { node.address }
        func text(_ node: Node, _ field: String) -> String? { reads.append(node.id + ":" + field); onRead?(node, field); return node.fields[field] }
        func same(_ left: Node, _ right: Node) -> Bool { left === right }
    }
    let browser = HistoryApplicationPolicy(id: "fixture.browser", name: "Fixture", browser: true, hosts: ["allowed.example"])
    let native = HistoryApplicationPolicy(id: "fixture.app", name: "Fixture", browser: false, hosts: [])
    let secure = Node("never-secure", role: "AXTextField", subrole: "AXSecureTextField", text: "password")
    let editable = Node("never-editable", role: "AXGroup", editable: true, text: "draft", children: [Node("never-editable-child", text: "draft child")])
    let foreign = Node("never-foreign", role: "AXWebArea", url: "https://other.example/private", text: "foreign", children: [Node("never-foreign-child", text: "foreign child")])
    let unknownFrame = Node("never-unknown-frame", role: "AXGroup", subrole: "AXWebFrame", text: "unknown frame body", children: [Node("never-frame-child", text: "unknown frame child")])
    let same = Node("never-same-frame", role: "AXWebArea", url: "https://allowed.example/embedded", text: "same frame")
    let page = Node("approved-main", role: "AXWebArea", url: "https://allowed.example/path?secret=DROP#token", text: "approved body\u{1}\n\ttext", children: [secure, editable, foreign, same, unknownFrame, Node("approved-static", text: String(repeating: "中😀", count: 6000))])
    page.fields["AXTitle"] = String(repeating: "中😀", count: 1000)
    let root = Node("never-browser-window", role: "AXWindow", children: [Node("never-address-bar", role: "AXTextField", text: "https://other.example/secret"), page])
    let reader = Reader()
    let sampled = historySample(reader, root: root, policy: browser) { _, _ in true }
    try require(sampled?.url?.sanitized == "https://allowed.example/path" && sampled?.url?.original.contains("secret=DROP") == true, "History URL redaction failed")
    try require(sampled?.text.contains("approved body\n\ttext") == true && sampled!.text.utf8.count <= historyTextLimit && sampled!.title.utf8.count <= historyTitleLimit, "History text bounds or control filter failed")
    try require(reader.reads.allSatisfy { !$0.hasPrefix("never-") }, "History read editable, secure, browser UI or nested frame text")
    let blocked = Reader(); page.address = "https://other.example/private"
    try require(historySample(blocked, root: root, policy: browser) { _, _ in true } == nil && blocked.reads.isEmpty, "History read text before host authorization")
    page.address = "https://allowed.example/path?secret=DROP#token"
    let unidentified = Reader()
    try require(historySample(unidentified, root: root, policy: native) { _, _ in true } == nil && unidentified.reads.isEmpty, "Unmarked browser fell back to native text")
    let document = Node("never-http-document", role: "AXWindow", document: "https://other.example/document", text: "web body")
    let documentReader = Reader()
    try require(historySample(documentReader, root: document, policy: native) { _, _ in true } == nil && documentReader.reads.isEmpty, "Document URL bypassed browser policy")
    let race = Reader(); var checks = 0
    try require(historySample(race, root: root, policy: browser) { _, _ in checks += 1; return checks == 1 } == nil && checks == 2, "Changed foreground/window/URL was accepted after reading")
    let before = Reader()
    try require(historySample(before, root: root, policy: browser) { _, _ in false } == nil && before.reads.isEmpty, "Stale foreground/window was read")
    for address in ["https://user:pass@allowed.example/private", "file:///private/file", "https://allowed.example.evil.invalid/", "https://unknown.example/"] {
        try require(HistoryURL.allowed(address, hosts: browser.hosts) == nil, "History accepted an unapproved URL")
    }
    for role in ["AXTextArea", "AXComboBox", "AXSearchField"] {
        let node = Node("never-control", role: role, text: "draft", children: [Node("never-control-child", text: "draft")]), control = Reader()
        try require(historySample(control, root: node, policy: native) { _, _ in true } == nil && control.reads.isEmpty, "History editable role was read")
    }
    let wide = Node("wide", role: "AXWindow", children: (0..<1001).map { Node("child-\($0)", text: "metadata only") }), limited = Reader()
    try require(historySample(limited, root: wide, policy: native) { _, _ in true } == nil && limited.reads.isEmpty, "History metadata budget failed open")
    let changed = Reader()
    changed.onRead = { _, _ in page.address = "https://allowed.example/path?secret=CHANGED#token" }
    try require(historySample(changed, root: root, policy: browser) { candidate, budget in historyVerifyDocument(changed, window: root, candidate: candidate, policy: browser, budget: &budget) } == nil, "Raw URL query race was accepted")
    page.address = "https://allowed.example/path?secret=DROP#token"
    let changing = Node("changing", role: "AXWindow", text: "must not retain draft"), changingReader = Reader()
    changingReader.onRead = { node, _ in node.meta = HistoryMetadata(role: "AXGroup", subrole: "", editable: true, documentURL: nil) }
    try require(historySample(changingReader, root: changing, policy: native) { _, _ in true } == nil, "Editable transition was retained")
    let noRole = Reader()
    try require(historySample(noRole, root: Node("unknown-role", role: "", text: "must not read"), policy: native) { _, _ in true } == nil && noRole.reads.isEmpty, "Unknown AX role failed open")
    for value in ["127.1", "0127.0.0.1", "0x7f000001", "*.example.com", "example.com:443", "UPPER.example", "a..b"] { try require(historyHost(value) == nil, "Invalid exact history hostname accepted") }
    try require(historyHost("127.0.0.1") == "127.0.0.1" && historyHost("localhost") == "localhost" && historyURLString(URL(string: "https://allowed.example/path")) == "https://allowed.example/path", "Canonical hostname/URL metadata failed")
    for action in ["snapshot", "click", "drag", "type", "key", "request_permissions", "apps", "status"] {
        var rejected = false; do { _ = try HistoryCommand.parse(["action": action]) } catch { rejected = true }; try require(rejected, "History-only accepted normal computer action")
    }
    let configuration: [String: Any] = ["action": "history_start", "applications": [["app_id": "fixture.closed.app", "name": "Not running", "browser": false, "hosts": []]]]
    guard case .start(let policies) = try HistoryCommand.parse(configuration) else { throw HelperError(description: "History start parsing failed") }
    var session = HistorySession(); session.start(policies); try require(session.running && session.pending == "initial", "History start state failed")
    guard case .stop = try HistoryCommand.parse(["action": "history_stop"]) else { throw HelperError(description: "History stop parsing failed") }
    session.stop(); try require(!session.running && session.policies.isEmpty && session.pending == nil && session.fingerprint == nil, "History stop retained state")
    print("history-self-test passed: host-before-text; editable-secure; nested-frame; URL-redaction; scope-race; editable-race; canonical-hosts; metadata-budget; history-only; stop")
}
