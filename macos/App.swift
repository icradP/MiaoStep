// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import QuartzCore

// Transparent padding can cross the menu bar or screen edge.
final class PetPanel: NSPanel {
    override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

final class MiaoStep: NSObject, NSApplicationDelegate {
    private let input = Input()
    private let settings = PetSettings()
    private var settingsWindow: SettingsWindow?
    private let shortcuts = NSMenu()
    private let sizes = NSMenu()
    private var skinItems: [NSMenuItem] = []
    private var waitingItem: NSMenuItem!
    private var followItem: NSMenuItem!
    private let panel = PetPanel(
        contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
        backing: .buffered, defer: false)
    private let layer = CALayer()
    private let colors = CGColorSpace(name: CGColorSpace.sRGB)!
    private let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private var link: CADisplayLink?
    private var display: NSScreen?
    private var lastPoint: NSPoint?
    private var lastDraw = 0.0
    private var lastButtons: UInt8 = 0
    private var fps: UInt32 = 120

    func applicationDidFinishLaunching(_ notification: Notification) {
        panel.title = "MiaoStep"
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.isMovable = false
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        panel.animationBehavior = .none
        let view = NSView()
        view.layer = layer
        view.wantsLayer = true
        panel.contentView = view
        if let button = status.button {
            button.image = NSImage(systemSymbolName: "cat.fill", accessibilityDescription: "喵步 MiaoStep")
            button.toolTip = "喵步 · 左键打开菜单，右键打开设置"
            // A permanent status.menu consumes both buttons before the
            // custom action can distinguish a secondary click.
            button.target = self
            button.action = #selector(statusClicked(_:))
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }
        makeShortcuts()
        settings.changed = { [weak self] in self?.applySettings() }
        applySettings()
        if CommandLine.arguments.contains("--settings") { showSettings() }
    }

    private func makeShortcuts() {
        shortcuts.addItem(withTitle: "喵步 MiaoStep", action: nil, keyEquivalent: "")
        for (index, name) in settings.names.enumerated() {
            let item = shortcuts.addItem(withTitle: name, action: #selector(changeSkin(_:)), keyEquivalent: "")
            item.tag = index
            item.target = self
            skinItems.append(item)
        }
        shortcuts.addItem(.separator())
        for (name, points) in PetSettings.sizes {
            let item = sizes.addItem(withTitle: name, action: #selector(changeSize(_:)), keyEquivalent: "")
            item.tag = points
            item.target = self
        }
        shortcuts.addItem(withTitle: "角色大小", action: nil, keyEquivalent: "").submenu = sizes
        waitingItem = shortcuts.addItem(withTitle: "演示等待动作", action: #selector(load), keyEquivalent: "")
        waitingItem.target = self
        followItem = shortcuts.addItem(withTitle: "暂停跟随", action: #selector(toggle), keyEquivalent: "p")
        followItem.target = self
        shortcuts.addItem(.separator())
        shortcuts.addItem(withTitle: "设置…", action: #selector(showSettings), keyEquivalent: ",").target = self
        shortcuts.addItem(withTitle: "退出喵步", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q").target = NSApp
    }

    @objc private func statusClicked(_ button: NSStatusBarButton) {
        let event = NSApp.currentEvent
        if event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true {
            showSettings()
            return
        }
        let y = button.isFlipped ? button.bounds.maxY + 3 : button.bounds.minY - 3
        button.highlight(true)
        defer { button.highlight(false) }
        shortcuts.popUp(positioning: nil, at: NSPoint(x: 0, y: y), in: button)
    }

    @objc private func showSettings() {
        if settingsWindow == nil { settingsWindow = SettingsWindow(settings: settings) }
        settingsWindow?.present()
    }

    @objc private func changeSkin(_ sender: NSMenuItem) { settings.skin = sender.tag }
    @objc private func changeSize(_ sender: NSMenuItem) { settings.points = sender.tag }
    @objc private func load() { settings.loading.toggle() }
    @objc private func toggle() { settings.follow.toggle() }

    private func applySettings() {
        input.skin = UInt32(settings.skin)
        input.points = UInt32(settings.points)
        input.loading = settings.loading
        input.configureWheel(enabled: settings.roll, direction: settings.tracking.wheelMode ?? 0,
                             reversed: settings.tracking.reverseWheel ?? false)
        input.activity = true
        miaostep_options(settings.roll ? 1 : 0, settings.sit ? 1 : 0, settings.volume ? 1 : 0)
        miaostep_configure(input.skin, settings.behavior, settings.detail.bridge)
        for item in skinItems { item.state = item.tag == settings.skin ? .on : .off }
        for item in sizes.items { item.state = item.tag == settings.points ? .on : .off }
        waitingItem.state = settings.loading ? .on : .off
        followItem.title = settings.follow ? "暂停跟随" : "恢复跟随"
        if settings.follow {
            if link == nil { start() }
        } else if link != nil {
            link?.invalidate()
            link = nil
            display = nil
            input.stop()
            panel.orderOut(nil)
        }
    }

    private func start() {
        input.start()
        lastPoint = nil
        draw()
        panel.orderFrontRegardless()
    }

    @objc private func tick(_ sender: CADisplayLink) { draw() }

    private func draw() {
        let now = ProcessInfo.processInfo.systemUptime
        let point = NSEvent.mouseLocation
        let buttons = UInt8(NSEvent.pressedMouseButtons & 7)
        // Avoid covering the controls with the transparent follower.
        let overSettings = settingsWindow.map { $0.isKeyWindow && $0.frame.contains(point) } ?? false
        if layer.isHidden != overSettings { layer.isHidden = overSettings }
        let volume = input.volume(at: now)
        if !input.activity && volume == 0 && point == lastPoint && buttons == lastButtons
            && now - lastDraw < 0.90 / Double(fps)
        {
            return
        }
        guard let screen = NSScreen.screens.first(where: { $0.frame.contains(point) }) ?? NSScreen.main else {
            return
        }
        if screen !== display {
            display = screen
            link?.invalidate()
            let clock = screen.displayLink(target: self, selector: #selector(tick(_:)))
            clock.add(to: .main, forMode: .common)
            link = clock
        }
        let frame = input.sample(at: point, time: now, buttons: buttons, screen: screen, volume: volume)
        lastPoint = point
        lastButtons = buttons
        lastDraw = now
        fps = max(1, frame.fps)
        let n = Int(frame.pixels)
        guard let pixels = frame.data,
            let provider = CGDataProvider(data: Data(bytes: pixels, count: n * n * 4) as CFData),
            let image = CGImage(
                width: n, height: n, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: n * 4, space: colors,
                bitmapInfo: [
                    .byteOrder32Little, CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue),
                ],
                provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return }
        let width = CGFloat(input.points)
        let scale = screen.backingScaleFactor
        let x = point.x + CGFloat(frame.x)
        let y = point.y - CGFloat(frame.y) - width
        let bounds = NSRect(
            x: (x * scale).rounded() / scale, y: (y * scale).rounded() / scale, width: width, height: width)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if panel.frame != bounds { panel.setFrame(bounds, display: false) }
        layer.contentsScale = scale
        layer.contents = image
        CATransaction.commit()
    }
}

@_cdecl("miaostep_run")
public func miaostepRun() {
    let app = NSApplication.shared
    let delegate = MiaoStep()
    app.setActivationPolicy(.accessory)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
}
