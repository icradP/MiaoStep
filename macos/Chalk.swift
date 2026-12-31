// SPDX-License-Identifier: AGPL-3.0-only
import AppKit

// Ink stays behind the sprites. A separate input surface exists only
// while drawing. Neither window takes ownership of ordinary desktop clicks.
private final class ChalkPanel: NSPanel {
    override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    override var canBecomeKey: Bool { !ignoresMouseEvents }
    override var canBecomeMain: Bool { false }

    init(_ screen: NSScreen, input: Bool) {
        super.init(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        animationBehavior = .none
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isOpaque = false
        hasShadow = false
        ignoresMouseEvents = !input
        acceptsMouseMovedEvents = input
        level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + (input ? 4 : -3))
        backgroundColor = input ? NSColor.black.withAlphaComponent(0.006) : .clear
    }
}

private final class WritingView: NSView {
    weak var chalk: DesktopChalk?
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() {
        if let pen = chalk?.cursor { addCursorRect(bounds, cursor: pen) }
    }
    private func sample(_ event: NSEvent, _ kind: UInt8) {
        guard let point = window?.convertPoint(toScreen: event.locationInWindow) else { return }
        chalk?.sample(point, kind)
    }
    override func mouseMoved(with event: NSEvent) { sample(event, 0) }
    override func mouseDown(with event: NSEvent) {
        window?.makeKey()
        sample(event, 1)
    }
    override func mouseDragged(with event: NSEvent) { sample(event, 2) }
    override func mouseUp(with event: NSEvent) { sample(event, 3) }
    override func rightMouseDown(with event: NSEvent) {}
    override func rightMouseUp(with event: NSEvent) { chalk?.exitDrawing() }
    override func cancelOperation(_ sender: Any?) { chalk?.exitDrawing() }
    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { chalk?.exitDrawing() }
        else if event.keyCode == 51 { chalk?.command(21) }
        else { super.keyDown(with: event) }
    }
}

final class DesktopChalk {
    private var floors = [ChalkPanel]()
    private var sheets = [ChalkPanel]()
    private struct TileID: Hashable { let x: Int; let y: Int }
    private var tiles = [[TileID: (CALayer, UInt64)]]()
    private var penRevision: UInt64 = 0
    private var dirty = false
    private(set) var cursor: NSCursor?
    private(set) var active = false
    var wake: (() -> Void)?

    private func image(_ tile: MiaoToy) -> CGImage? {
        let n = Int(tile.pixels)
        guard let pixels = tile.data, n > 0,
              let provider = CGDataProvider(data: Data(bytes: pixels, count: n*n*4) as CFData)
        else { return nil }
        return CGImage(width:n, height:n, bitsPerComponent:8, bitsPerPixel:32, bytesPerRow:n*4,
            space:CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo:[.byteOrder32Little,
                CGBitmapInfo(rawValue:CGImageAlphaInfo.premultipliedFirst.rawValue)],
            provider:provider, decode:nil, shouldInterpolate:true, intent:.defaultIntent)
    }

    func sample(_ point: NSPoint, _ kind: UInt8) {
        guard active else { return }
        let tip = miaostep_chalk_input(Float(point.x), -Float(point.y), kind)
        if tip.revision != penRevision, let cg = image(tip) {
            let n = CGFloat(tip.points)
            cursor = NSCursor(image: NSImage(cgImage:cg,size:NSSize(width:n,height:n)),
                              hotSpot:NSPoint(x:CGFloat(tip.x),y:CGFloat(tip.y)))
            penRevision = tip.revision
        }
        cursor?.set()
        if kind != 0 { dirty = true; wake?() }
    }

    func command(_ id: UInt32) {
        guard (20...22).contains(id), active || !FencePicker.active else { return }
        active = miaostep_chalk_command(id) != 0
        if active && sheets.isEmpty {
            sample(NSEvent.mouseLocation, 0)
            for screen in NSScreen.screens {
                let window = ChalkPanel(screen, input:true)
                let view = WritingView(frame: NSRect(origin:.zero,size:screen.frame.size))
                view.chalk = self
                window.contentView = view
                window.makeFirstResponder(view)
                sheets.append(window)
                window.orderFrontRegardless()
            }
            (sheets.first { $0.frame.contains(NSEvent.mouseLocation) } ?? sheets.first)?.makeKey()
            cursor?.set()
        } else if !active && !sheets.isEmpty {
            sheets.forEach { $0.orderOut(nil) }
            sheets.removeAll()
            NSCursor.arrow.set()
        }
        dirty = true
        flush()
        wake?()
    }

    func exitDrawing() { if active { command(20) } }

    func resetSurfaces() {
        exitDrawing()
        floors.forEach { $0.orderOut(nil) }
        tiles.removeAll()
        floors.removeAll()
        dirty = true
    }

    // Coalesce high-rate pointer events and copy only modified tiles.
    func flush() {
        guard dirty else { return }
        dirty = false
        let count = miaostep_chalk_tiles(nil,0)
        if count == 0 {
            floors.forEach { $0.orderOut(nil) }
            tiles.removeAll()
            floors.removeAll()
            return
        }
        if floors.isEmpty {
            for screen in NSScreen.screens {
                let panel = ChalkPanel(screen,input:false)
                let view = NSView(frame:NSRect(origin:.zero,size:screen.frame.size))
                view.wantsLayer = true
                view.layer?.masksToBounds = true
                panel.contentView = view
                floors.append(panel)
                tiles.append([:])
            }
        }
        var parts = Array(repeating:MiaoToy(),count:count)
        _ = parts.withUnsafeMutableBufferPointer { miaostep_chalk_tiles($0.baseAddress,$0.count) }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (i,panel) in floors.enumerated() {
            var old = Set(tiles[i].keys)
            for part in parts {
                let n = CGFloat(part.points)
                let box = NSRect(x:CGFloat(part.x),y:-CGFloat(part.y)-n,width:n,height:n)
                guard box.intersects(panel.frame) else { continue }
                let key = TileID(x:Int(part.x),y:Int(part.y))
                old.remove(key)
                if let cached = tiles[i][key], cached.1 == part.revision { continue }
                guard let cg = image(part) else { continue }
                let layer = tiles[i][key]?.0 ?? CALayer()
                if layer.superlayer == nil { panel.contentView?.layer?.addSublayer(layer) }
                layer.frame = box.offsetBy(dx:-panel.frame.minX,dy:-panel.frame.minY)
                layer.contentsScale = CGFloat(part.pixels)/n
                layer.contents = cg
                tiles[i][key] = (layer,part.revision)
            }
            for key in old { tiles[i].removeValue(forKey:key)?.0.removeFromSuperlayer() }
            if tiles[i].isEmpty {panel.orderOut(nil)}
            else if !panel.isVisible {panel.orderFrontRegardless()}
        }
        CATransaction.commit()
    }
}
