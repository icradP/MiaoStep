// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import QuartzCore

private weak var sharedDelegate: MiaoStep?

// Keep the short invitation alive through playback. The shared simulation
// emits only the leading edge, never a new sound for every rendered frame.
private var invitation: NSSound?

@_cdecl("miaostep_play_invitation")
public func miaostepPlayInvitation(_ bytes: UnsafePointer<UInt8>, _ count: Int) {
    if invitation == nil {
        invitation = NSSound(data: Data(bytes: bytes, count: count))
    }
    invitation?.play()
}

@_cdecl("miaostep_update_available")
public func miaostepUpdateAvailable(_ tag: UnsafePointer<CChar>) {
    let version = String(cString: tag)
    DispatchQueue.main.async { sharedDelegate?.offerUpdate(version) }
}

// The separate updater has verified the bundle and is waiting for normal
// AppKit termination, including the cursor and screen capture cleanup.
@_cdecl("miaostep_quit_for_update")
public func miaostepQuitForUpdate() {
    DispatchQueue.main.async { NSApp.terminate(nil) }
}

// Last resort when neither version could reopen. The helper has no panel.
@_cdecl("miaostep_update_error")
public func miaostepUpdateError(_ text: UnsafePointer<CChar>) {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let alert = NSAlert()
    alert.messageText = "喵步更新未完成"
    alert.informativeText = String(cString: text)
    alert.runModal()
}

@_cdecl("miaostep_notify_settings_changed")
public func miaostepNotifySettingsChanged() {
    DispatchQueue.main.async {
        sharedDelegate?.reloadFromRust()
    }
}

/// CoreGraphics grayscale text mask rasterizer for custom Unicode/Chinese/Emoji speech bubbles.
@_cdecl("miaostep_raster_label")
public func miaostepRasterLabel(
    _ textPtr: UnsafePointer<CChar>?,
    _ px: UInt32,
    _ maxW: UInt32,
    _ maxH: UInt32,
    _ outBuf: UnsafeMutablePointer<UInt8>?,
    _ outW: UnsafeMutablePointer<UInt32>?,
    _ outH: UnsafeMutablePointer<UInt32>?
) -> UInt8 {
    guard let textPtr, let outBuf, let outW, let outH, maxW >= 16, maxH >= 16 else { return 0 }
    let text = String(cString: textPtr).trimmingCharacters(in: .whitespacesAndNewlines)
    if text.isEmpty { return 0 }

    let font = NSFont.systemFont(ofSize: CGFloat(max(9, px)), weight: .semibold)
    let para = NSMutableParagraphStyle()
    para.alignment = .center
    para.lineBreakMode = .byClipping
    let attrs: [NSAttributedString.Key: Any] = [
        .font: font,
        .foregroundColor: NSColor.white,
        .paragraphStyle: para,
    ]
    let nsText = text as NSString
    let measured = nsText.boundingRect(
        with: NSSize(width: CGFloat(maxW), height: CGFloat(maxH)),
        options: [.usesLineFragmentOrigin, .usesFontLeading],
        attributes: attrs
    )
    let w = min(Int(maxW), max(4, Int(ceil(measured.width)) + 4))
    let h = min(Int(maxH), max(4, Int(ceil(measured.height)) + 4))

    let gray = CGColorSpaceCreateDeviceGray()
    memset(outBuf, 0, w * h)
    guard
        let ctx = CGContext(
            data: outBuf,
            width: w,
            height: h,
            bitsPerComponent: 8,
            bytesPerRow: w,
            space: gray,
            bitmapInfo: CGImageAlphaInfo.none.rawValue
        )
    else { return 0 }

    NSGraphicsContext.saveGraphicsState()
    let gctx = NSGraphicsContext(cgContext: ctx, flipped: true)
    NSGraphicsContext.current = gctx
    ctx.translateBy(x: 0, y: CGFloat(h))
    ctx.scaleBy(x: 1, y: -1)
    let drawRect = NSRect(
        x: (CGFloat(w) - measured.width) * 0.5,
        y: (CGFloat(h) - measured.height) * 0.5,
        width: measured.width + 2,
        height: measured.height + 2
    )
    nsText.draw(with: drawRect, options: [.usesLineFragmentOrigin, .usesFontLeading], attributes: attrs)
    NSGraphicsContext.restoreGraphicsState()

    // Crop tight bounding box around non-zero coverage pixels so bubble sizing matches Windows GDI.
    var minX = w, maxX = 0, minY = h, maxY = 0
    for y in 0..<h {
        let row = y * w
        for x in 0..<w where outBuf[row + x] > 12 {
            if x < minX { minX = x }
            if x >= maxX { maxX = x + 1 }
            if y < minY { minY = y }
            if y >= maxY { maxY = y + 1 }
        }
    }
    guard minX < maxX && minY < maxY else { return 0 }
    let cw = maxX - minX
    let ch = maxY - minY
    if minX != 0 || minY != 0 || cw != w {
        var cropped = [UInt8](repeating: 0, count: cw * ch)
        for y in 0..<ch {
            let srcStart = (minY + y) * w + minX
            let dstStart = y * cw
            for x in 0..<cw {
                cropped[dstStart + x] = outBuf[srcStart + x]
            }
        }
        for i in 0..<(cw * ch) {
            outBuf[i] = cropped[i]
        }
    }
    outW.pointee = UInt32(cw)
    outH.pointee = UInt32(ch)
    return 1
}

// Transparent padding can cross the menu bar or screen edge.
final class PetPanel: NSPanel {
    override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

// A single window can be cropped at a Spaces boundary. Each display
// presents its portion of the same CGImage in screen points.
final class PetSurface {
    let screen: NSScreen
    let panel = PetPanel(
        contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
        backing: .buffered, defer: false)
    let sprite = CALayer()

    init(screen: NSScreen) {
        self.screen = screen
        panel.title = "MiaoStep"
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.acceptsMouseMovedEvents = true
        panel.hidesOnDeactivate = false
        panel.isMovable = false
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        panel.animationBehavior = .none
        let view = NSView()
        let clip = CALayer()
        view.layer = clip
        view.wantsLayer = true
        view.clipsToBounds = true
        clip.addSublayer(sprite)
        panel.contentView = view
    }

    func hide() {
        if panel.isVisible { panel.orderOut(nil) }
    }

    func present(_ image: CGImage, at bounds: NSRect) {
        let area = screen.frame
        guard area.intersects(bounds) else {
            hide()
            return
        }
        // Keep this window on its own display even for a one-pixel
        // intersection. Offsetting the child layer clips without scaling.
        let width = min(area.width, bounds.width)
        let height = min(area.height, bounds.height)
        let window = NSRect(
            x: min(max(bounds.minX, area.minX), area.maxX - width),
            y: min(max(bounds.minY, area.minY), area.maxY - height),
            width: width, height: height)
        if panel.frame != window { panel.setFrame(window, display: false) }
        let frame = panel.frame
        sprite.frame = bounds.offsetBy(dx: -frame.minX, dy: -frame.minY)
        sprite.contentsScale = CGFloat(image.width) / bounds.width
        sprite.contents = image
        if !panel.isVisible { panel.orderFrontRegardless() }
    }
}

// A caught ball can slide with the cat's chest without spinning. The
// bitmap revision describes the artwork, independently of its placement.
private final class ToySurface {
    let windows: [PetSurface]
    private var cached: (revision: UInt64, bounds: NSRect, image: CGImage)?

    init(screens: [NSScreen]) {
        windows = screens.map { screen in
            let surface = PetSurface(screen: screen)
            surface.panel.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue - 1)
            return surface
        }
    }

    func hide() {
        windows.forEach { $0.hide() }
        cached = nil
    }

    func present(_ toy: MiaoToy, at bounds: NSRect, makeImage: (UnsafePointer<UInt32>, Int) -> CGImage?) {
        let image: CGImage
        if let cached, cached.revision == toy.revision, cached.image.width == Int(toy.pixels) {
            guard cached.bounds != bounds else { return }
            image = cached.image
        } else {
            guard let data = toy.data, let next = makeImage(data, Int(toy.pixels)) else {
                hide()
                return
            }
            image = next
        }
        for window in windows { window.present(image, at: bounds) }
        cached = (toy.revision, bounds, image)
    }
}

final class MiaoStep: NSObject, NSApplicationDelegate {
    private static let sizes = [("随屏幕自动缩放", 0), ("迷你 (64)", 64), ("精巧 (88)", 88),
                                ("紧凑 (112)", 112), ("小 (152)", 152), ("中 (190)", 190), ("大 (224)", 224)]
    private let input = Input()
    private let focus = ScreenFocus()
    private weak var interactivePanel: PetPanel?
    private var interiors: [PetPanel] = []
    private var boxes = [MiaoDisplay](repeating: MiaoDisplay(), count: 26)
    private var panelWindow: PanelWindow?
    private let shortcuts = NSMenu()
    private let sizesMenu = NSMenu()
    private var skinItems: [NSMenuItem] = []
    private var waitingItem: NSMenuItem!
    private var followItem: NSMenuItem!
    private let hotkeys = DesktopHotkeys()
    private let chalk = DesktopChalk()
    private var petVisible = true
    private var followEnabled = true
    private var screens: [NSScreen] = []
    private var screenFrames: [NSRect] = []
    private var surfaces: [PetSurface] = []
    private var markerSurfaces: [PetSurface] = []
    private var toySurfaces: [ToySurface] = []
    private var installedCursor: NSCursor?
    private var previousCursor: NSCursor?
    private var entrySurfaces: [PetSurface] = []
    private var entryBounds: NSRect = .zero
    private var lastBounds: NSRect = .zero
    private var hiddenOverPanel = false
    private let colors = CGColorSpace(name: CGColorSpace.sRGB)!
    private let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private var link: CADisplayLink?
    private var display: NSScreen?
    private var lastPoint: NSPoint?
    private var lastDraw = 0.0
    private var lastButtons: UInt8 = 0
    private var fps: UInt32 = 120
    private var appliedLinkFps: UInt32 = 0
    private var updateVersion: String?

    func offerUpdate(_ version: String) {
        updateVersion = version
        guard let button = status.button else { return }
        button.toolTip = "喵步 \(version) 可用，点按菜单查看更新"
        button.image = NSImage(systemSymbolName: "arrow.down.circle.fill", accessibilityDescription: button.toolTip)
        status.length = NSStatusItem.variableLength
        button.imagePosition = .imageLeading
        button.title = " 喵步有更新"
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { [weak self] in
            self?.status.button?.title = ""
            self?.status.length = NSStatusItem.squareLength
        }
    }

    @objc private func showUpdates() {
        miaostep_show_updates()
        if let button = status.button {
            button.title = ""
            button.image = NSImage(systemSymbolName: "cat.fill", accessibilityDescription: "喵步 MiaoStep")
            button.toolTip = "喵步 · 左键快捷菜单，右键打开统一面板与 3D 工坊"
        }
        status.length = NSStatusItem.squareLength
        showSettings()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        sharedDelegate = self
        if let button = status.button {
            button.image = NSImage(systemSymbolName: "cat.fill", accessibilityDescription: "喵步 MiaoStep")
            button.toolTip = "喵步 · 左键快捷菜单，右键打开统一面板与 3D 工坊"
            button.target = self
            button.action = #selector(statusClicked(_:))
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }

        // Recover CADisplayLink cleanly when an external monitor is unplugged or wakes from sleep.
        NotificationCenter.default.addObserver(
            self, selector: #selector(screensChanged(_:)),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(screensChanged(_:)),
            name: NSWorkspace.screensDidWakeNotification, object: nil)

        applyLaunchArguments()
        chalk.wake = { [weak self] in
            self?.input.activity = true
            self?.input.writing = self?.chalk.active ?? false
        }
        input.hover = { [weak self] point in self?.routeClick(at: point) }
        hotkeys.onCommand = { [weak self] action in self?.runCommand(action) }
        syncControls()
        if CommandLine.arguments.contains("--settings") || CommandLine.arguments.contains("--panel") {
            showSettings()
        }
        if CommandLine.arguments.contains("--update-relaunch") {
            // Acknowledge only after the first turn of the AppKit run loop.
            DispatchQueue.main.async {
                FileHandle.standardOutput.write(Data("ready\n".utf8))
            }
        } else if CommandLine.arguments.contains("--update-rollback") {
            DispatchQueue.main.async {
                let alert = NSAlert()
                alert.messageText = "喵步更新未完成"
                alert.informativeText = "已重新启动原版本。请在软件更新中重试，或打开下载目录手动安装。"
                alert.runModal()
            }
        }
    }

    private func applyLaunchArguments() {
        let args = CommandLine.arguments
        if let idx = args.firstIndex(of: "-selectedSkin"), idx + 1 < args.count {
            let wanted = args[idx + 1]
            let count = miaostep_skin_count()
            for i in 0..<count {
                if let ptr = miaostep_name(i), String(cString: ptr) == wanted {
                    miaostep_select_skin(i)
                    break
                }
            }
        }
    }

    private func releaseCursor() {
        guard let cursor = installedCursor else { return }
        if NSCursor.current === cursor { (previousCursor ?? NSCursor.arrow).set() }
        installedCursor = nil
        previousCursor = nil
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        focus.retryUnavailable()
        input.activity = true
    }

    func applicationWillResignActive(_ notification: Notification) { releaseCursor() }
    func applicationWillTerminate(_ notification: Notification) {
        focus.stop()
        releaseCursor()
    }

    // Keep nonactivating interiors under the art. A rapid down event can
    // arrive before the window server applies the first hover hit test.
    private func updateInteriors() {
        let count = boxes.withUnsafeMutableBufferPointer { miaostep_hit_boxes($0.baseAddress, $0.count) }
        while interiors.count > count { interiors.removeLast().orderOut(nil) }
        for index in 0..<count {
            let box = boxes[index]
            let x = CGFloat(box.left).rounded(.up), y = CGFloat(-box.bottom).rounded(.up)
            let frame = NSRect(x: x, y: y, width: CGFloat(box.right).rounded(.down) - x,
                               height: CGFloat(-box.top).rounded(.down) - y)
            if index == interiors.count {
                let panel = PetPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
                                     backing: .buffered, defer: false)
                panel.isOpaque = false
                // A fully clear panel is skipped by the window server.
                panel.backgroundColor = NSColor.black.withAlphaComponent(1.0 / 255.0)
                panel.hasShadow = false
                panel.hidesOnDeactivate = false
                panel.isMovable = false
                panel.acceptsMouseMovedEvents = true
                panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
                panel.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue - 2)
                panel.animationBehavior = .none
                interiors.append(panel)
            }
            let panel = interiors[index]
            if frame.isEmpty { panel.orderOut(nil); continue }
            if panel.frame != frame { panel.setFrame(frame, display: false) }
            if !panel.isVisible { panel.orderFrontRegardless() }
        }
    }

    private func routeClick(at point: NSPoint) {
        guard !followEnabled, petVisible, !chalk.active else { setInteractive(nil); return }
        // A press owns its window until release, even outside its bounds.
        guard input.captured == 0 else { return }
        let hit = Int(miaostep_parked_hit(Float(point.x), -Float(point.y)))
        let group: [PetSurface]
        if hit == 1 {
            group = surfaces
        } else if hit >= 2 && hit - 2 < toySurfaces.count {
            group = toySurfaces[hit - 2].windows
        } else {
            setInteractive(nil)
            return
        }
        let surface = group.first { $0.panel.isVisible && $0.panel.frame.contains(point) }
        setInteractive(surface?.panel)
    }

    private func setInteractive(_ next: PetPanel?) {
        guard interactivePanel !== next else { return }
        interactivePanel?.ignoresMouseEvents = true
        next?.ignoresMouseEvents = false
        interactivePanel = next
    }

    private func hideSurfaces() {
        setInteractive(nil)
        interiors.forEach { $0.orderOut(nil) }
        interiors.removeAll()
        focus.stop()
        releaseCursor()
        for toy in toySurfaces { toy.hide() }
        markerSurfaces.forEach { $0.hide() }
        surfaces.forEach { $0.hide() }
        entrySurfaces.forEach { $0.hide() }
        entryBounds = .zero
    }

    private func refreshSurfaces() {
        chalk.resetSurfaces()
        hideSurfaces()
        toySurfaces.removeAll()
        markerSurfaces.removeAll()
        entrySurfaces.removeAll()
        screens = NSScreen.screens
        surfaces = screens.map { PetSurface(screen: $0) }
        // A refresh-rate change can replace NSScreen objects without
        // changing any desktop coordinates. Keep the chase in progress.
        let current = screens.map { $0.frame }
        if current.count != screenFrames.count || !current.allSatisfy({ screenFrames.contains($0) }) {
            lastBounds = .zero
            miaostep_reset_tracking()
        }
        screenFrames = current
        let frames = current.map { f in
            return MiaoDisplay(left: Float(f.minX), top: -Float(f.maxY),
                               right: Float(f.maxX), bottom: -Float(f.minY))
        }
        let ids = screens.map { $0.fenceID }
        ids.withUnsafeBufferPointer { keys in
            frames.withUnsafeBufferPointer { miaostep_set_displays($0.baseAddress, keys.baseAddress, $0.count) }
        }
    }

    @objc private func screensChanged(_ notification: Notification) {
        panelWindow?.syncDesktopControls()
        guard petVisible else { return }
        link?.invalidate()
        link = nil
        display = nil
        appliedLinkFps = 0
        refreshSurfaces()
        input.activity = true
        draw()
    }

    func reloadFromRust() {
        miaostep_reload_profile()
        syncControls()
    }

    private func syncControls() {
        followEnabled = miaostep_follow_enabled() != 0
        input.parked = !followEnabled
        if followEnabled {
            setInteractive(nil)
            interiors.forEach { $0.orderOut(nil) }
            interiors.removeAll()
        }
        petVisible = miaostep_pet_visible() != 0
        hotkeys.refresh()
        rebuildShortcuts()
        input.activity = true
        if petVisible {
            if link == nil { start() } else { draw() }
        } else if link != nil {
            chalk.resetSurfaces()
            link?.invalidate()
            link = nil
            display = nil
            appliedLinkFps = 0
            input.stop()
            hideSurfaces()
        }
    }

    func chalkCommand(_ action: UInt32) -> Bool {
        guard petVisible, !FencePicker.active, input.captured == 0 else { return false }
        setInteractive(nil)
        releaseCursor()
        chalk.command(action)
        return true
    }

    private func runCommand(_ action: UInt32) {
        if (20...22).contains(action) {
            if !chalkCommand(action) { NSSound.beep() }
            return
        }
        if chalk.active { chalk.exitDrawing() }
        if action == 10 { // controls::SETTINGS, independent of pet visibility
            showSettings()
            panelWindow?.expandSettings()
            return
        }
        guard miaostep_command(action) != 0 else { NSSound.beep(); return }
        syncControls()
        panelWindow?.syncDesktopControls()
    }

    private func rebuildShortcuts() {
        shortcuts.removeAllItems()
        sizesMenu.removeAllItems()
        skinItems.removeAll()

        shortcuts.addItem(withTitle: "喵步 MiaoStep", action: nil, keyEquivalent: "")
        let count = Int(miaostep_skin_count())
        let activeSkin = Int(miaostep_current_skin())
        for index in 0..<count {
            guard let ptr = miaostep_name(UInt32(index)) else { continue }
            let name = String(cString: ptr)
            let item = shortcuts.addItem(withTitle: name, action: #selector(changeSkin(_:)), keyEquivalent: "")
            item.tag = index
            item.target = self
            item.state = index == activeSkin ? .on : .off
            skinItems.append(item)
        }
        shortcuts.addItem(.separator())
        let currentPoints = Int(miaostep_size_choice())
        for (name, points) in Self.sizes {
            let item = sizesMenu.addItem(withTitle: name, action: #selector(changeSize(_:)), keyEquivalent: "")
            item.tag = points
            item.target = self
            item.state = points == currentPoints ? .on : .off
        }
        sizesMenu.addItem(.separator())
        sizesMenu.addItem(withTitle: "自定义大小与透明度…", action: #selector(showSettings), keyEquivalent: "").target = self
        shortcuts.addItem(withTitle: "角色大小", action: nil, keyEquivalent: "").submenu = sizesMenu
        waitingItem = shortcuts.addItem(withTitle: "演示等待动作", action: #selector(toggleLoading), keyEquivalent: "")
        waitingItem.target = self
        waitingItem.state = input.loading ? .on : .off
        followItem = shortcuts.addItem(
            withTitle: followEnabled ? "暂停跟随" : "恢复跟随",
            action: #selector(toggleFollow), keyEquivalent: "p")
        followItem.target = self
        shortcuts.addItem(withTitle: petVisible ? "隐藏小猫" : "显示小猫",
                          action: #selector(toggleVisibility), keyEquivalent: "").target = self
        shortcuts.addItem(.separator())
        shortcuts.addItem(withTitle: "设置与 3D 角色工坊…", action: #selector(showSettings), keyEquivalent: ",").target = self
        let updates = updateVersion.map { "查看喵步 \($0) 更新…" } ?? "检查更新…"
        shortcuts.addItem(withTitle: updates, action: #selector(showUpdates), keyEquivalent: "").target = self
        shortcuts.addItem(withTitle: "退出喵步", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q").target = NSApp
    }

    @objc private func statusClicked(_ button: NSStatusBarButton) {
        let event = NSApp.currentEvent
        if event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true {
            showSettings()
            return
        }
        rebuildShortcuts()
        let y = button.isFlipped ? button.bounds.maxY + 3 : button.bounds.minY - 3
        button.highlight(true)
        defer { button.highlight(false) }
        shortcuts.popUp(positioning: nil, at: NSPoint(x: 0, y: y), in: button)
    }

    @objc private func showSettings() {
        chalk.exitDrawing()
        if panelWindow == nil { panelWindow = PanelWindow() }
        panelWindow?.present()
    }

    @objc private func changeSkin(_ sender: NSMenuItem) {
        runCommand(100 + UInt32(max(0, sender.tag)))
    }

    @objc private func changeSize(_ sender: NSMenuItem) {
        miaostep_select_size(UInt32(sender.tag))
        panelWindow?.syncDesktopControls()
        rebuildShortcuts()
        input.activity = true
        draw()
    }

    @objc private func toggleLoading() {
        input.loading.toggle()
        input.activity = true
        rebuildShortcuts()
        draw()
    }

    @objc private func toggleFollow() { runCommand(1) }
    @objc private func toggleVisibility() { runCommand(2) }

    private func start() {
        refreshSurfaces()
        input.start()
        lastPoint = nil
        draw()
    }

    @objc private func tick(_ sender: CADisplayLink) { draw() }

    private func updateLinkRate(_ targetFps: UInt32) {
        guard let link, appliedLinkFps != targetFps else { return }
        appliedLinkFps = targetFps
        let clamped = Float(max(12, min(144, targetFps)))
        link.preferredFrameRateRange = CAFrameRateRange(
            minimum: min(24, clamped), maximum: clamped, preferred: clamped)
    }

    private func draw() {
        guard petVisible else { return }
        let now = ProcessInfo.processInfo.systemUptime
        chalk.flush()
        let point = NSEvent.mouseLocation
        let buttons = chalk.active ? UInt8(0) : UInt8(NSEvent.pressedMouseButtons & 7)
        if chalk.active {
            if NSEvent.pressedMouseButtons == 0 { chalk.sample(point,0) }
            else { chalk.cursor?.set() }
        }

        // Pause desktop cat rasterization when hovering or dragging controls in our own PanelWindow,
        // except on the interactive Playground test stage where the user may want to watch the cat!
        let allowOverPanel = miaostep_allow_cat_over_panel() != 0
        // NSCursor only owns pointer presentation inside our own views.
        // Other applications keep their own cursor and input semantics.
        let ownsPointer = !chalk.active && allowOverPanel && NSApp.isActive && panelWindow?.isKeyWindow == true
            && panelWindow?.frame.contains(point) == true
        input.keepArrow = !ownsPointer
        if !ownsPointer { releaseCursor() }
        let inOwnDrag = !allowOverPanel && NSApp.isActive && buttons != 0 && panelWindow?.isKeyWindow == true
            && panelWindow?.frame.contains(point) == false && lastButtons != 0 && hiddenOverPanel
        let overPanel = followEnabled && !allowOverPanel && (panelWindow.map { win in
            win.isVisible && win.isKeyWindow && win.frame.contains(point)
        } ?? false)

        if (!chalk.active && (overPanel || inOwnDrag)) || FencePicker.active {
            if !hiddenOverPanel {
                hiddenOverPanel = true
                hideSurfaces()
                miaostep_reset_tracking()
            }
            lastPoint = point
            lastButtons = buttons
            return
        }
        if hiddenOverPanel {
            hiddenOverPanel = false
            input.activity = true
        }

        let volume = input.volume(at: now)
        if !input.activity && volume == 0 && point == lastPoint && buttons == lastButtons
            && now - lastDraw < 0.90 / Double(fps)
        {
            return
        }
        // Keep the animation clock and backing scale on the pet's display
        // when an unrelated pointer crosses onto another desktop.
        let anchor = !followEnabled && !lastBounds.isEmpty
            ? NSPoint(x: lastBounds.midX, y: lastBounds.midY) : point
        guard let screen = screenContaining(anchor, in: screens) ?? screens.first else {
            return
        }
        if screen !== display || link == nil {
            display = screen
            link?.invalidate()
            let clock = screen.displayLink(target: self, selector: #selector(tick(_:)))
            clock.add(to: .main, forMode: .common)
            link = clock
            appliedLinkFps = 0
        }
        // Both parts share the highest backing density in use. Backing
        // density is independent of the logical size on each display.
        var scale = screen.backingScaleFactor
        for other in screens where other.frame.intersects(lastBounds) || other.frame.intersects(entryBounds) {
            scale = max(scale, other.backingScaleFactor)
        }
        let accepted = followEnabled ? buttons : buttons & input.captured
        let frame = input.sample(at: point, time: now, buttons: accepted,
                                 screen: screen, volume: volume, renderScale: scale)
        focus.update(screens, now: now)
        lastPoint = point
        lastButtons = buttons
        lastDraw = now
        fps = max(chalk.active ? 60 : 1, frame.fps)
        updateLinkRate(fps)
        let n = Int(frame.pixels)
        guard n > 0, let pixels = frame.data else { return }
        let width = CGFloat(frame.points)
        func desktopBounds(_ dx: Float, _ dy: Float, _ width: CGFloat) -> NSRect {
            let x = point.x + CGFloat(dx)
            let y = point.y - CGFloat(dy) - width
            return NSRect(x: (x * scale).rounded() / scale, y: (y * scale).rounded() / scale,
                          width: width, height: width)
        }
        func makeImage(_ data: UnsafePointer<UInt32>, _ n: Int) -> CGImage? {
            guard let provider = CGDataProvider(data: Data(bytes: data, count: n * n * 4) as CFData)
            else { return nil }
            return CGImage(
                width: n, height: n, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: n * 4, space: colors,
                bitmapInfo: [
                    .byteOrder32Little, CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue),
                ],
                provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        }
        func present(_ data: UnsafePointer<UInt32>, _ dx: Float, _ dy: Float,
                     on windows: [PetSurface], count: Int, extent: CGFloat, primary: Bool = false) -> NSRect {
            let width = extent
            guard let image = makeImage(data, count) else {
                windows.forEach { $0.hide() }
                if primary { releaseCursor() }
                return .zero
            }
            if primary && ownsPointer && frame.attached != 0 {
                let canvas = NSSize(width: width, height: width)
                let art = NSImage(cgImage: image, size: canvas)
                let hot = NSPoint(x: min(width - 1, max(0, -CGFloat(dx))),
                                  y: min(width - 1, max(0, -CGFloat(dy))))
                if previousCursor == nil { previousCursor = NSCursor.current }
                if frame.yarn == 0 {
                    let glyph = previousCursor ?? NSCursor.arrow
                    art.lockFocus()
                    glyph.image.draw(at: NSPoint(x: hot.x - glyph.hotSpot.x,
                        y: width - hot.y - glyph.image.size.height + glyph.hotSpot.y),
                        from: .zero, operation: .sourceOver, fraction: 1)
                    art.unlockFocus()
                }
                let cursor = NSCursor(image: art, hotSpot: hot)
                cursor.set()
                installedCursor = cursor
                windows.forEach { $0.hide() }
                return .zero
            }
            if primary {
                if ownsPointer && frame.yarn != 0 {
                    // The pet bitmap already carries the yarn at the tip.
                    if installedCursor == nil || installedCursor?.image.size.width != 2 {
                        if previousCursor == nil { previousCursor = NSCursor.current }
                        installedCursor = NSCursor(image: NSImage(size: NSSize(width: 2, height: 2)), hotSpot: .zero)
                    }
                    installedCursor?.set()
                } else { releaseCursor() }
            }
            let bounds = desktopBounds(dx, dy, width)
            for surface in windows { surface.present(image, at: bounds) }
            return bounds
        }
        // Both windows come from one Rust sample. Commit together even
        // when the openings are on different Spaces or backing scales.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let count = Int(frame.toy_count)
        while toySurfaces.count > count {
            toySurfaces.removeLast().hide()
        }
        if let toys = frame.toys {
            for index in 0..<count {
                if index >= toySurfaces.count {
                    toySurfaces.append(ToySurface(screens: screens))
                }
                let toy = toys[index]
                let bounds = desktopBounds(toy.x, toy.y, CGFloat(toy.points))
                toySurfaces[index].present(toy, at: bounds, makeImage: makeImage)
            }
        }
        if let entry = frame.entry_data {
            if entrySurfaces.isEmpty { entrySurfaces = screens.map { PetSurface(screen: $0) } }
            entryBounds = present(entry, frame.entry_x, frame.entry_y, on: entrySurfaces, count: n, extent: width)
        } else if !entryBounds.isEmpty {
            entrySurfaces.forEach { $0.hide() }
            entryBounds = .zero
        }
        if let marker = frame.marker_data {
            if markerSurfaces.isEmpty { markerSurfaces = screens.map { PetSurface(screen: $0) } }
            _ = present(marker, frame.marker_x, frame.marker_y, on: markerSurfaces,
                        count: Int(frame.marker_pixels), extent: CGFloat(frame.marker_points))
        } else {
            markerSurfaces.forEach { $0.hide() }
        }
        lastBounds = present(pixels, frame.x, frame.y, on: surfaces, count: n, extent: width, primary: true)
        if !followEnabled { updateInteriors() }
        CATransaction.commit()
        if !followEnabled { routeClick(at: point) }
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
