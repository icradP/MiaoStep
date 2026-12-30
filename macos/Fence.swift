// SPDX-License-Identifier: AGPL-3.0-only
import AppKit

extension NSScreen {
    var fenceID: UInt32 {
        (deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
    }

    // AppKit uses Y-up desktop points. Each rectangle in the shared
    // settings is local to its screen, measured downwards from the top.
    func fencePart(_ box: NSRect) -> [String: Any]? {
        let r = frame.intersection(box)
        guard !r.isEmpty, r.width >= 96, r.height >= 96 else { return nil }
        return ["id": fenceID,
                "screen": [frame.minX, -frame.maxY, frame.width, frame.height],
                "area": [r.minX - frame.minX, frame.maxY - r.maxY, r.width, r.height]]
    }
}

// Transparent AppKit windows keep the desktop visible. No screenshots,
// event tap or system-wide mouse hook is required.
final class FencePicker {
    private static var current: FencePicker?
    static var active: Bool { current != nil }
    private weak var owner: NSWindow?
    private var reply: ((Any?, String?) -> Void)?
    private var windows = [NSWindow]()
    private var observers = [NSObjectProtocol]()

    static func begin(from window: NSWindow?, reply: @escaping (Any?, String?) -> Void) {
        guard current == nil, let window, !NSScreen.screens.isEmpty else {
            reply(#"{"ok":false,"error":"暂时无法划定活动范围。"}"#, nil)
            return
        }
        let picker = FencePicker()
        current = picker
        picker.owner = window
        picker.reply = reply
        picker.show()
    }

    private func show() {
        for screen in NSScreen.screens {
            let frame = screen.frame
            let panel = SelectionWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
            panel.isOpaque = false
            panel.backgroundColor = .clear
            panel.hasShadow = false
            panel.isReleasedWhenClosed = false
            panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            panel.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 3)
            panel.animationBehavior = .none
            let area = SelectionView(frame: NSRect(origin: .zero, size: frame.size))
            area.update = { [weak self] box, done in self?.update(box, done: done) }
            panel.contentView = area
            panel.makeFirstResponder(area)
            windows.append(panel)
            panel.orderFrontRegardless()
        }
        (windows.first { $0.frame.contains(NSEvent.mouseLocation) } ?? windows.first)?.makeKey()
        owner?.orderOut(nil)
        for name in [NSApplication.didResignActiveNotification, NSApplication.didChangeScreenParametersNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                self?.finish(nil)
            })
        }
    }

    private func update(_ box: NSRect?, done: Bool) {
        guard let box else { finish(nil); return }
        let parts = NSScreen.screens.compactMap { $0.fencePart(box) }
        for panel in windows {
            guard let area = panel.contentView as? SelectionView else { continue }
            let piece = box.intersection(panel.frame)
            area.selection = piece.isEmpty ? .zero : area.convert(panel.convertFromScreen(piece), from: nil)
            area.tooSmall = parts.isEmpty || (!piece.isEmpty && (piece.width < 96 || piece.height < 96))
            area.needsDisplay = true
        }
        if done && !parts.isEmpty { finish(parts) }
    }

    private func finish(_ parts: [[String: Any]]?) {
        guard let reply else { return }
        self.reply = nil
        for token in observers { NotificationCenter.default.removeObserver(token) }
        for panel in windows { panel.orderOut(nil) }
        windows.removeAll()
        Self.current = nil
        if NSApp.isActive { owner?.makeKeyAndOrderFront(nil) } else { owner?.orderFront(nil) }
        if let parts {
            reply(["ok": true, "data": parts] as [String: Any], nil)
        } else {
            reply(#"{"ok":true,"data":null}"#, nil)
        }
    }
}

private final class SelectionWindow: NSWindow {
    override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    override var canBecomeKey: Bool { true }
    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { (contentView as? SelectionView)?.update?(nil, true) }
        else { super.keyDown(with: event) }
    }
}

private final class SelectionView: NSView {
    var update: ((NSRect?, Bool) -> Void)?
    private var anchor: NSPoint?
    var selection = NSRect.zero
    var tooSmall = false
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .crosshair) }
    override func cancelOperation(_ sender: Any?) { update?(nil, true) }
    override func rightMouseDown(with event: NSEvent) { update?(nil, true) }

    override func mouseDown(with event: NSEvent) {
        window?.makeKey()
        anchor = window?.convertPoint(toScreen: event.locationInWindow)
    }

    private func drag(_ event: NSEvent, done: Bool) {
        guard let anchor, let end = window?.convertPoint(toScreen: event.locationInWindow) else { return }
        let box = NSRect(x: min(anchor.x, end.x), y: min(anchor.y, end.y),
                         width: abs(anchor.x - end.x), height: abs(anchor.y - end.y)).integral
        update?(box, done)
    }

    override func mouseDragged(with event: NSEvent) { drag(event, done: false) }
    override func mouseUp(with event: NSEvent) {
        drag(event, done: true)
        anchor = nil
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.withAlphaComponent(0.34).setFill()
        bounds.fill(using: .copy)
        let ink = tooSmall ? NSColor.systemRed : NSColor.systemYellow
        if !selection.isEmpty {
            ink.withAlphaComponent(0.07).setFill()
            selection.fill(using: .copy)
            let line = NSBezierPath(roundedRect: selection.insetBy(dx: 1.5, dy: 1.5), xRadius: 4, yRadius: 4)
            ink.setStroke()
            line.lineWidth = 3
            line.setLineDash([9, 5], count: 2, phase: 0)
            line.stroke()
        }
        let size = selection.isEmpty ? "" : "   \(Int(selection.width)) × \(Int(selection.height))"
        let hint = tooSmall ? "每屏至少选 96 × 96 点，红色部分不计入" : "拖动划定活动范围，可跨屏"
        let text = (hint + size + "    ·    Esc 或右键取消") as NSString
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 15, weight: .semibold), .foregroundColor: NSColor.white
        ]
        let box = text.size(withAttributes: attributes)
        let origin = NSPoint(x: (bounds.width-box.width)/2, y: bounds.height*0.08)
        NSColor.black.withAlphaComponent(0.8).setFill()
        NSBezierPath(roundedRect: NSRect(origin: origin, size: box).insetBy(dx: -18, dy: -11),
                     xRadius: 18, yRadius: 18).fill()
        text.draw(at: origin, withAttributes: attributes)
    }
}
