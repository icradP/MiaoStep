// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import ScreenCaptureKit

/// Share each occupied display's small stream between gaze and lighting.
/// Lighting never enables the gaze detector, nor does gaze enable colour sampling.
final class ScreenFocus {
    private var feeds: [CGDirectDisplayID: DisplayFeed] = [:]
    private var nextScan: TimeInterval = 0

    func stop() {
        for feed in feeds.values { feed.stop() }
        feeds.removeAll()
        nextScan = 0
        miaostep_light_stop()
    }

    func update(_ screens: [NSScreen], now: TimeInterval) {
        guard now >= nextScan else { return }
        nextScan = now + 0.10
        var x: Float = 0, y: Float = 0
        let mode = miaostep_screen_mode(&x, &y)
        if mode == 1 { miaostep_screen_access(CGPreflightScreenCaptureAccess() ? 1 : 0) }
        let gaze = mode == 2 ? screenContaining(NSPoint(x: CGFloat(x), y: -CGFloat(y)), in: screens) : nil
        var live = Set<CGDirectDisplayID>()
        for screen in screens {
            let r = screen.frame
            let bounds = MiaoDisplay(left: Float(r.minX), top: -Float(r.maxY),
                                     right: Float(r.maxX), bottom: -Float(r.minY))
            let observe = screen === gaze
            let light = miaostep_light_wanted(bounds) != 0
            guard observe || light,
                  let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
            else { continue }
            let id = number.uint32Value
            live.insert(id)
            let feed = feeds[id] ?? DisplayFeed()
            feeds[id] = feed
            feed.update(id, bounds: bounds, observe: observe, light: light, now: now)
        }
        for id in feeds.keys.filter({ !live.contains($0) }) { feeds.removeValue(forKey: id)?.stop() }
    }
}

private final class DisplayFeed: NSObject, SCStreamOutput, SCStreamDelegate {
    private var observe = false
    private var light = false
    private let width = 96, height = 54
    private var stream: SCStream?
    private var display: CGDirectDisplayID?
    private var bounds = MiaoDisplay()
    private var generation = 0
    private var retryAt: TimeInterval = 0
    private var firstFrameDue: TimeInterval?

    func stop() {
        if light { miaostep_light_remove(bounds, 0) }
        generation &+= 1
        display = nil
        firstFrameDue = nil
        let old = stream
        stream = nil
        old?.stopCapture { _ in }
    }

    private func unavailable() {
        stop()
        if observe { miaostep_screen_access(0) }
        if light { miaostep_light_remove(bounds, 1) }
        retryAt = ProcessInfo.processInfo.systemUptime + 4
    }

    func update(_ id: CGDirectDisplayID, bounds next: MiaoDisplay, observe: Bool,
                light: Bool, now: TimeInterval) {
        if bounds.left != next.left || bounds.top != next.top ||
            bounds.right != next.right || bounds.bottom != next.bottom {
            stop()
            bounds = next
        }
        if self.light && !light { miaostep_light_remove(bounds, 0) }
        self.light = light
        self.observe = observe
        if let deadline = firstFrameDue, now > deadline {
            unavailable()
            return
        }
        guard display != id, now >= retryAt else { return }
        // Only an explicit click in Settings may request screen access.
        guard CGPreflightScreenCaptureAccess() else { unavailable(); return }
        if observe { miaostep_screen_access(1) }
        display = id
        firstFrameDue = now + 3
        let ticket = generation
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, _ in
            DispatchQueue.main.async {
                guard let self, self.generation == ticket else { return }
                guard let content, let source = content.displays.first(where: { $0.displayID == id })
                else { self.unavailable(); return }
                self.start(source, excluding: content.applications.filter { $0.processID == getpid() })
            }
        }
    }

    private func start(_ source: SCDisplay, excluding apps: [SCRunningApplication]) {
        let filter = SCContentFilter(display: source, excludingApplications: apps, exceptingWindows: [])
        let cfg = SCStreamConfiguration()
        cfg.width = width * 2
        cfg.height = height * 2
        cfg.preservesAspectRatio = false
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: 5)
        cfg.queueDepth = 3
        cfg.pixelFormat = kCVPixelFormatType_32BGRA
        cfg.showsCursor = false
        cfg.capturesAudio = false
        let capture = SCStream(filter: filter, configuration: cfg, delegate: self)
        do {
            try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: .main)
        } catch {
            unavailable()
            return
        }
        stream = capture
        capture.startCapture { [weak self, weak capture] error in
            DispatchQueue.main.async {
                guard let self, let capture, self.stream === capture else { return }
                if error != nil { self.unavailable() }
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            if self?.stream === stream { self?.unavailable() }
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard self.stream === stream, type == .screen,
              let image = sampleBuffer.imageBuffer,
              CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess else { return }
        defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(image) else { return }
        let w = CVPixelBufferGetWidth(image), h = CVPixelBufferGetHeight(image)
        guard w > 0 && h > 0 else { return }
        firstFrameDue = nil
        let stride = CVPixelBufferGetBytesPerRow(image)
        // The window server can align output dimensions. Map the buffer
        // actually delivered to the grid instead of dropping padded frames.
        var grid = observe ? [UInt8](repeating: 0, count: width * height) : []
        var colors = light ? [UInt32](repeating: 0, count: width * height) : []
        for y in 0..<height {
            let row0 = base.advanced(by: (4*y+1)*h/(4*height) * stride).assumingMemoryBound(to: UInt8.self)
            let row1 = base.advanced(by: (4*y+3)*h/(4*height) * stride).assumingMemoryBound(to: UInt8.self)
            for x in 0..<width {
                let x0 = (4*x+1)*w/(4*width)*4
                let x1 = (4*x+3)*w/(4*width)*4
                func sum(_ k: Int) -> Int {
                    Int(row0[x0+k]) + Int(row1[x0+k]) + Int(row0[x1+k]) + Int(row1[x1+k])
                }
                let b = sum(0), g = sum(1), r = sum(2)
                let i = y * width + x
                if observe { grid[i] = UInt8((b * 29 + g * 150 + r * 77) >> 10) }
                if light { colors[i] = UInt32((r >> 2) << 16 | (g >> 2) << 8 | (b >> 2)) }
            }
        }
        if observe {
            grid.withUnsafeBufferPointer { miaostep_screen_grid(bounds, $0.baseAddress, $0.count) }
        }
        if light {
            colors.withUnsafeBufferPointer { miaostep_light_grid(bounds, $0.baseAddress, $0.count) }
        }
    }
}
