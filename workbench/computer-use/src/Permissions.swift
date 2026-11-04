import AppKit
import ApplicationServices

enum DesktopPermission: String {
    case accessibility, screenCapture = "screen_capture"
    var settingsURL: URL {
        URL(string: "x-apple.systempreferences:com.apple.preference.security?" +
            (self == .accessibility ? "Privacy_Accessibility" : "Privacy_ScreenCapture"))!
    }
    static func missing(accessibility: Bool, screenCapture: Bool) -> DesktopPermission? {
        if !accessibility { return .accessibility }
        return screenCapture ? nil : .screenCapture
    }
}

struct PermissionAttempts {
    private var opened: Set<String> = []
    mutating func claim(_ permission: DesktopPermission?, automatic: Bool) -> Bool {
        guard let permission else { return false }
        if automatic && opened.contains(permission.rawValue) { return false }
        opened.insert(permission.rawValue)
        return true
    }
}

@MainActor
final class DesktopPermissions {
    private var attempts = PermissionAttempts()
    func request(automatic: Bool) throws -> [String: Any] {
        try InputLifetime.shared.requireOpen()
        let missing = DesktopPermission.missing(accessibility: AXIsProcessTrusted(),
            screenCapture: CGPreflightScreenCaptureAccess())
        var opened = false
        if attempts.claim(missing, automatic: automatic), let missing {
            if missing == .accessibility {
                let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
                _ = AXIsProcessTrustedWithOptions(options)
            } else {
                // CG's request may wait on the human's OS dialog. Keep JSON-lines
                // and status polling responsive while that dialog is pending.
                DispatchQueue.global(qos: .userInitiated).async { _ = CGRequestScreenCaptureAccess() }
            }
            opened = NSWorkspace.shared.open(missing.settingsURL)
        }
        return ["settings_opened": opened, "permission_required": missing?.rawValue ?? "",
            "restart_may_be_required": missing != nil]
    }
    func requireGranted() throws {
        guard let missing = DesktopPermission.missing(accessibility: AXIsProcessTrusted(),
            screenCapture: CGPreflightScreenCaptureAccess()) else { return }
        let result = try request(automatic: true)
        let name = missing == .accessibility ? "辅助功能" : "录屏与系统录音"
        let guide = result["settings_opened"] as? Bool == true
            ? "已打开授权页面。" : "请通过桌面面板的权限按钮打开授权页面。"
        throw HelperError(description: "需要 macOS「\(name)」权限，\(guide)请检查 NEXUS Workbench 和 NEXUS Computer Use，开启后返回并重试；系统要求时请重启工作台。")
    }
}
