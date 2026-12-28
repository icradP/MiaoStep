// SPDX-License-Identifier: AGPL-3.0-only
import ApplicationServices
import Foundation

// Called on the dedicated Rust hit-test thread. No screen capture, titles,
// text values, keyboard monitoring or accessibility actions are needed.
private let systemElement: AXUIElement = {
    let system = AXUIElementCreateSystemWide()
    AXUIElementSetMessagingTimeout(system, 0.040)
    return system
}()

private let controlRoles: Set<String> = [
    "AXButton", "AXLink", "AXMenuButton", "AXMenuItem", "AXMenuBarItem", "AXCheckBox",
    "AXRadioButton", "AXSwitch", "AXPopUpButton", "AXComboBox", "AXDisclosureTriangle",
    "AXTab", "AXIncrementor",
]
private let textRoles: Set<String> = [
    "AXStaticText", "AXTextArea", "AXTextField", "AXHeading", "AXSearchField",
]

private func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var result: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &result) == .success else { return nil }
    return result
}

private func occupiedElement(_ element: AXUIElement) -> AXUIElement? {
    guard let role = attribute(element, kAXRoleAttribute) as? String else { return nil }
    if controlRoles.contains(role) { return element }
    // Icons and labels can be children of a larger clickable control.
    if textRoles.contains(role) || role == "AXImage" || role == "AXGroup" || role == "AXUnknown" {
        if let ref = attribute(element, kAXParentAttribute), CFGetTypeID(ref) == AXUIElementGetTypeID() {
            let parent = ref as! AXUIElement
            if let kind = attribute(parent, kAXRoleAttribute) as? String, controlRoles.contains(kind) {
                return parent
            }
        }
        if textRoles.contains(role) { return element }
        var actions: CFArray?
        if AXUIElementCopyActionNames(element, &actions) == .success,
           (actions as? [String])?.contains(kAXPressAction) == true { return element }
    }
    return nil
}

@_cdecl("miaostep_can_inspect_controls")
public func canInspectControls() -> UInt8 {
    AXIsProcessTrusted() ? 1 : 0
}

@_cdecl("miaostep_hit_control")
public func hitControl(_ x: Float, _ y: Float, _ out: UnsafeMutablePointer<MiaoDisplay>) -> UInt8 {
    autoreleasepool {
        // AppKit passes -mouseLocation.y. AX uses the top left of the
        // primary display even on monitors with negative coordinates.
        let height = CGDisplayBounds(CGMainDisplayID()).height
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(systemElement, x, y + Float(height), &hit) == .success,
              let hit, let target = occupiedElement(hit),
              let p = attribute(target, kAXPositionAttribute), CFGetTypeID(p) == AXValueGetTypeID(),
              let s = attribute(target, kAXSizeAttribute), CFGetTypeID(s) == AXValueGetTypeID()
        else { return 0 }
        var origin = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(p as! AXValue, .cgPoint, &origin),
              AXValueGetValue(s as! AXValue, .cgSize, &size) else { return 0 }
        out.pointee = MiaoDisplay(
            left: Float(origin.x), top: Float(origin.y - height),
            right: Float(origin.x + size.width), bottom: Float(origin.y + size.height - height))
        return 1
    }
}
